//! One trusted, non-preemptible boot probe, before GIC/scheduler initialization.
use crate::native;
use core::{arch::asm, ptr};
use kernel::bsp::{aspace, mmu, uart};
use kernel::ramfs::RamFs;
const BASE: u64 = aspace::USER_GIB4_BASE;
const PAGE: usize = 4096;
#[repr(align(4096))]
struct Frame([u8; PAGE]);
static mut CODE: Frame = Frame([0; PAGE]);
static mut STACK: Frame = Frame([0; PAGE]);
unsafe extern "C" {
    fn enter_init(pc: u64, sp: u64, fs: *const ()) -> u64;
}

fn copy_in(addr: u64, len: u64, dst: &mut [u8; 256]) -> Result<usize, u64> {
    if len > 256 {
        return Err((-22i64) as u64);
    }
    let offset = (addr & 4095) as usize;
    if offset + len as usize > PAGE {
        return Err((-14i64) as u64);
    }
    let page = match addr & !4095 {
        BASE => ptr::addr_of!(CODE),
        v if v == BASE + 3 * 4096 => ptr::addr_of!(STACK),
        _ => return Err((-14i64) as u64),
    };
    // Read via EL1's known identity alias only. Never dereference a caller VA.
    for (i, b) in dst[..len as usize].iter_mut().enumerate() {
        *b = unsafe {
            ptr::addr_of!((*page).0)
                .cast::<u8>()
                .add(offset + i)
                .read_volatile()
        };
    }
    Ok(len as usize)
}

fn write(addr: u64, len: u64) -> u64 {
    let mut buf = [0; 256];
    match copy_in(addr, len, &mut buf) {
        Ok(n) => {
            for &b in &buf[..n] {
                uart::putb(b);
            }
            len
        }
        Err(e) => e,
    }
}

// One child per call. Only stack memory is writable. Return byte count, zero
// at EOF or negative errno. The bit 16 of the result marks a dir.
fn readdir(fs: &RamFs<'_>, regs: &[u64; 20]) -> u64 {
    let mut buf = [0; 256];
    let len = match copy_in(regs[0], regs[1], &mut buf) {
        Ok(n) => n,
        Err(e) => return e,
    };
    let mut entries = match fs.read_dir(&buf[..len]) {
        Ok(it) => it,
        Err("ramfs: not a directory") => return (-20i64) as u64,
        Err(_) => return (-2i64) as u64,
    };
    if regs[2] >= kernel::ramfs::MAX_NODES as u64 {
        return 0;
    }
    let Some(entry) = entries.nth(regs[2] as usize) else {
        return 0;
    };
    let Some(off) = regs[3].checked_sub(BASE + 3 * 4096) else {
        return (-14i64) as u64;
    };
    if off > PAGE as u64 || entry.name.len() > PAGE - off as usize {
        return (-14i64) as u64;
    }
    if regs[4] < entry.name.len() as u64 {
        return (-34i64) as u64;
    }
    unsafe {
        ptr::copy_nonoverlapping(
            entry.name.as_ptr(),
            ptr::addr_of_mut!(STACK).cast::<u8>().add(off as usize),
            entry.name.len(),
        );
    }
    entry.name.len() as u64 | (u64::from(entry.is_dir) << 16)
}

// x19..x29 are preserved by AAPCS. Nonzero result unwinds to enter_init's caller.
#[unsafe(no_mangle)]
extern "C" fn dispatch_init(regs: &mut [u64; 20], esr: u64, fs: &RamFs<'_>) -> u64 {
    if esr >> 26 != 0x15 {
        uart::puts("el0: exception ESR=");
        uart::put_u64_decimal(esr);
        uart::puts("\n");
        return 2;
    }
    regs[0] = match (esr & 0xffff, regs[8]) {
        (native::GATE, 5) => write(regs[0], regs[1]),
        (native::GATE, 6) => return if regs[0] == 0 { 1 } else { 3 },
        (native::GATE, 7) => u64::from(uart::read_byte()),
        (native::GATE, 8) => readdir(fs, regs),
        _ => native::ENOSYS,
    };
    0
}

unsafe fn install(root: u64) {
    unsafe {
        asm!("dsb ishst","msr ttbr0_el1, {}","isb","tlbi vmalle1","dsb ish","isb",in(reg) root,options(nostack));
    }
}

/// # Safety
/// Only once on CPU0 with interrupts masked, before scheduler initialization.
pub unsafe fn run(image: &[u8], fs: &RamFs<'_>) {
    let Ok((entry, bytes)) = kernel::init_segment(image) else {
        uart::puts("el0: unsupported ELF\n");
        return;
    };
    let code = ptr::addr_of_mut!(CODE).cast::<u8>();
    let stack = ptr::addr_of_mut!(STACK).cast::<u8>();
    unsafe {
        let Some(root) = aspace::init_root(code as u64, stack as u64) else {
            uart::puts("el0: no page tables\n");
            return;
        };
        ptr::write_bytes(code, 0, PAGE);
        ptr::write_bytes(stack, 0, PAGE);
        ptr::copy_nonoverlapping(bytes.as_ptr(), code, bytes.len());
        let ctr: u64;
        asm!("mrs {}, ctr_el0",out(reg)ctr);
        let line = 4usize << ((ctr >> 16) & 15);
        for off in (0..PAGE).step_by(line) {
            asm!("dc cvau, {}",in(reg)code.add(off));
        }
        asm!("dsb ish", "ic iallu", "dsb ish", "isb");
        install(root);
        let status = enter_init(entry, aspace::USER_TEST_LIMIT, ptr::from_ref(fs).cast());
        install(mmu::default_kernel_ttbr0());
        uart::puts(match status {
            1 => "el0: init exit 0\n",
            2 => "el0: fault contained\n",
            _ => "el0: init failed\n",
        });
    }
}
