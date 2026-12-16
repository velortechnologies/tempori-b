//! One trusted, non-preemptible boot probe, before GIC/scheduler initialization.
use crate::native;
use core::{arch::asm, ptr};
use kernel::bsp::{aspace, mmu, uart};
const BASE: u64 = aspace::USER_GIB4_BASE;
const PAGE: usize = 4096;
#[repr(align(4096))]
struct Frame([u8; PAGE]);
static mut CODE: Frame = Frame([0; PAGE]);
static mut STACK: Frame = Frame([0; PAGE]);
unsafe extern "C" {
    fn enter_init(pc: u64, sp: u64) -> u64;
}

fn write(addr: u64, len: u64) -> u64 {
    if len > 256 {
        return (-22i64) as u64;
    }
    let offset = (addr & 4095) as usize;
    if offset + len as usize > PAGE {
        return (-14i64) as u64;
    }
    let page = match addr & !4095 {
        BASE => ptr::addr_of!(CODE),
        v if v == BASE + 3 * 4096 => ptr::addr_of!(STACK),
        _ => return (-14i64) as u64,
    };
    // Read via EL1's known identity alias only. Never dereference a caller VA.
    for i in 0..len as usize {
        uart::putb(unsafe { (*page).0.as_ptr().add(offset + i).read_volatile() });
    }
    len
}

// x19..x29 are preserved by AAPCS. Nonzero result unwinds to enter_init's caller.
#[unsafe(no_mangle)]
extern "C" fn dispatch_init(regs: &mut [u64; 20], esr: u64) -> u64 {
    if esr >> 26 != 0x15 {
        uart::puts("el0: exception ESR=");
        uart::put_u64_decimal(esr);
        uart::puts("\n");
        return 2;
    }
    regs[0] = match (esr & 0xffff, regs[8]) {
        (native::GATE, 5) => write(regs[0], regs[1]),
        (native::GATE, 6) => return if regs[0] == 0 { 1 } else { 3 },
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
pub unsafe fn run(image: &[u8]) {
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
        let status = enter_init(entry, aspace::USER_TEST_LIMIT);
        install(mmu::default_kernel_ttbr0());
        uart::puts(match status {
            1 => "el0: init exit 0\n",
            2 => "el0: fault contained\n",
            _ => "el0: init failed\n",
        });
    }
}
