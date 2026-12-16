//! Trusted, synchronous boot programs before GIC/scheduler initialization.
use crate::native;
use core::cell::Cell;
use core::{arch::asm, ptr};
use kernel::bsp::{aspace, mmu, uart};
use kernel::ramfs::{Dir, RamFs};
const BASE: u64 = aspace::USER_GIB4_BASE;
const PAGE: usize = 4096;
#[repr(align(4096))]
struct Frame([u8; PAGE]);
#[cfg(feature = "smp")]
const FRAMES: usize = kernel::topology::JOBS;
#[cfg(not(feature = "smp"))]
const FRAMES: usize = 2;
static mut CODE: [Frame; FRAMES] = [const { Frame([0; PAGE]) }; FRAMES];
static mut STACK: [Frame; FRAMES] = [const { Frame([0; PAGE]) }; FRAMES];
#[derive(Clone, Copy)]
struct Slot {
    code: *mut u8,
    stack: *mut u8,
    root: u64,
}
impl Slot {
    unsafe fn new(i: usize) -> Option<Self> {
        unsafe {
            let code = ptr::addr_of_mut!(CODE[i].0).cast::<u8>();
            let stack = ptr::addr_of_mut!(STACK[i].0).cast::<u8>();
            Some(Self {
                code,
                stack,
                root: aspace::init_root(code as u64, stack as u64)?,
            })
        }
    }
}
struct Context<'a> {
    fs: &'a RamFs<'a>,
    slot: Slot,
    child: Option<Slot>,
    cwd: Cell<Dir>,
}
unsafe extern "C" {
    fn enter_init(pc: u64, sp: u64, fs: *const ()) -> u64;
}

fn copy_in(slot: Slot, addr: u64, len: u64, dst: &mut [u8; 256]) -> Result<usize, u64> {
    if len > 256 {
        return Err((-22i64) as u64);
    }
    let offset = (addr & 4095) as usize;
    if offset + len as usize > PAGE {
        return Err((-14i64) as u64);
    }
    let page = match addr & !4095 {
        BASE => slot.code,
        v if v == BASE + 3 * 4096 => slot.stack,
        _ => return Err((-14i64) as u64),
    };
    // Read via EL1's known identity alias only. Never dereference a caller VA.
    for (i, b) in dst[..len as usize].iter_mut().enumerate() {
        *b = unsafe { page.add(offset + i).read_volatile() };
    }
    Ok(len as usize)
}

fn write(slot: Slot, addr: u64, len: u64) -> u64 {
    let mut buf = [0; 256];
    match copy_in(slot, addr, len, &mut buf) {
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
fn readdir(ctx: &Context<'_>, regs: &[u64; 20]) -> u64 {
    let mut buf = [0; 256];
    let len = match copy_in(ctx.slot, regs[0], regs[1], &mut buf) {
        Ok(n) => n,
        Err(e) => return e,
    };
    let mut entries = match ctx.fs.read_dir_at(ctx.cwd.get(), &buf[..len]) {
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
    match copy_out(ctx.slot, regs[3], regs[4], entry.name) {
        Ok(n) => n | (u64::from(entry.is_dir) << 16),
        Err(e) => e,
    }
}

fn copy_out(slot: Slot, addr: u64, capacity: u64, data: &[u8]) -> Result<u64, u64> {
    let fault = (-14i64) as u64;
    let off = addr.checked_sub(BASE + 3 * 4096).ok_or(fault)?;
    if off > PAGE as u64 || data.len() > PAGE - off as usize {
        return Err(fault);
    }
    if capacity < data.len() as u64 {
        return Err((-34i64) as u64);
    }
    unsafe {
        ptr::copy_nonoverlapping(data.as_ptr(), slot.stack.add(off as usize), data.len());
    }
    Ok(data.len() as u64)
}

fn fs_call(ctx: &Context<'_>, regs: &[u64; 20]) -> u64 {
    let mut buf = [0; 256];
    let len = match copy_in(ctx.slot, regs[0], regs[1], &mut buf) {
        Ok(n) => n,
        Err(e) => return e,
    };
    let path = &buf[..len];
    let cwd = ctx.cwd.get();
    let result = if regs[8] == 10 {
        ctx.fs.directory(cwd, path).map(|dir| {
            ctx.cwd.set(dir);
            0
        })
    } else {
        ctx.fs.read_at(cwd, path).map(|data| {
            let rest = data.get(regs[2] as usize..).unwrap_or_default();
            let n = rest.len().min(256).min(regs[4] as usize);
            if n == 0 {
                return 0;
            }
            copy_out(ctx.slot, regs[3], regs[4], &rest[..n]).unwrap_or_else(|e| e)
        })
    };
    match result {
        Ok(n) => n,
        Err("ramfs: not a directory") => (-20i64) as u64,
        Err("ramfs: is a directory") => (-21i64) as u64,
        Err(_) => (-2i64) as u64,
    }
}

// x19..x29 are preserved by AAPCS. Nonzero result unwinds to enter_init's caller.
#[unsafe(no_mangle)]
extern "C" fn dispatch_init(regs: &mut [u64; 20], esr: u64, raw: *const Context<'_>) -> u64 {
    #[cfg(feature = "smp")]
    if raw.is_null() {
        return crate::secondary::job_call(regs, esr);
    }
    // enter_init saves the live launch context on the private EL1 stack.
    let ctx = unsafe { &*raw };
    if esr >> 26 != 0x15 {
        uart::puts("el0: exception ESR=");
        uart::put_u64_decimal(esr);
        uart::puts("\n");
        return 2;
    }
    regs[0] = match (esr & 0xffff, regs[8]) {
        (native::GATE, 5) => write(ctx.slot, regs[0], regs[1]),
        (native::GATE, 6) => return if regs[0] == 0 { 1 } else { 3 },
        (native::GATE, 7) => u64::from(uart::read_byte()),
        (native::GATE, 8) => readdir(ctx, regs),
        (native::GATE, 9) => spawn_wait(ctx, regs),
        (native::GATE, 10 | 11) => fs_call(ctx, regs),
        _ => native::ENOSYS,
    };
    0
}

unsafe fn install(root: u64) {
    unsafe {
        asm!("dsb ishst","msr ttbr0_el1, {}","isb","tlbi vmalle1","dsb ish","isb",in(reg) root,options(nostack));
    }
}

// argv and env are separate NUL-delimited 256-byte blocks. No user pointer
// survives the switch. A child cannot recursively consume another slot.
fn spawn_wait(ctx: &Context<'_>, regs: &[u64; 20]) -> u64 {
    let Some(slot) = ctx.child else {
        return (-11i64) as u64;
    };
    let mut path = [0u8; 256];
    let mut args = [0u8; 256];
    let mut env = [0u8; 256];
    let len = match copy_in(ctx.slot, regs[0], regs[1], &mut path) {
        Ok(n) => n,
        Err(e) => return e,
    };
    if copy_in(ctx.slot, regs[2], 256, &mut args).is_err()
        || copy_in(ctx.slot, regs[3], 256, &mut env).is_err()
    {
        return (-14i64) as u64;
    }
    if args[255] != 0 || env[255] != 0 || args[0] == 0 {
        return (-22i64) as u64;
    }
    let Ok(image) = ctx.fs.read_at(ctx.cwd.get(), &path[..len]) else {
        return (-2i64) as u64;
    };
    let child = Context {
        fs: ctx.fs,
        slot,
        child: None,
        cwd: ctx.cwd.clone(),
    };
    unsafe { launch(&child, image, &args, &env, ctx.slot.root) }
}

unsafe fn launch(
    ctx: &Context<'_>,
    image: &[u8],
    args: &[u8; 256],
    env: &[u8; 256],
    restore: u64,
) -> u64 {
    let Some(entry) = (unsafe { prepare(ctx.slot, image, args, env) }) else {
        return (-8i64) as u64;
    };
    unsafe {
        install(ctx.slot.root);
        let status = enter_init(
            entry,
            aspace::USER_TEST_LIMIT - 512,
            ptr::from_ref(ctx).cast(),
        );
        install(restore);
        match status {
            1 => 0,
            2 => 139,
            _ => 1,
        }
    }
}

/// # Safety
/// Only once on CPU0 with interrupts masked, before scheduler initialization.
pub unsafe fn run(image: &[u8], fs: &RamFs<'_>, name: &[u8]) {
    let (Some(slot), Some(child)) = (unsafe { Slot::new(0) }, unsafe { Slot::new(1) }) else {
        uart::puts("el0: no page tables\n");
        return;
    };
    let ctx = Context {
        fs,
        slot,
        child: Some(child),
        cwd: Cell::default(),
    };
    let mut args = [0; 256];
    args[..name.len()].copy_from_slice(name);
    let mut env = [0; 256];
    let defaults = b"PATH=/bin\0";
    env[..defaults.len()].copy_from_slice(defaults);
    let status = unsafe { launch(&ctx, image, &args, &env, mmu::default_kernel_ttbr0()) };
    uart::puts(match status {
        0 => "el0: init exit 0\n",
        139 => "el0: fault contained\n",
        _ => "el0: init failed\n",
    });
}

unsafe fn prepare(slot: Slot, image: &[u8], args: &[u8; 256], env: &[u8; 256]) -> Option<u64> {
    let (entry, bytes) = kernel::init_segment(image).ok()?;
    let Slot { code, stack, .. } = slot;
    unsafe {
        ptr::write_bytes(code, 0, PAGE);
        ptr::write_bytes(stack, 0, PAGE);
        ptr::copy_nonoverlapping(bytes.as_ptr(), code, bytes.len());
        ptr::copy_nonoverlapping(args.as_ptr(), stack.add(PAGE - 512), 256);
        ptr::copy_nonoverlapping(env.as_ptr(), stack.add(PAGE - 256), 256);
        let ctr: u64;
        asm!("mrs {}, ctr_el0",out(reg)ctr);
        let line = 4usize << ((ctr >> 16) & 15);
        for off in (0..PAGE).step_by(line) {
            asm!("dc cvau, {}",in(reg)code.add(off));
        }
        asm!("dsb ish", "ic iallu", "dsb ish", "isb");
    }
    Some(entry)
}
#[cfg(feature = "smp")]
mod jobs {
    use super::*;
    use core::sync::atomic::{
        AtomicU64,
        Ordering::{Acquire, Release},
    };
    use kernel::memory::UserMap;
    use kernel::topology::JOBS;
    const HEAP_BASE: u64 = BASE + PAGE as u64;
    // Each scheduled job is pinned to one PE and may have only one
    // synchronous exception in this code at a time. Never hold a reference
    // across a yield. A peer can only enqueue a packet, not touch this map.
    static mut MAPS: [UserMap; JOBS] = [const { UserMap::new() }; JOBS];
    static HEAPS: [AtomicU64; JOBS] = [const { AtomicU64::new(0) }; JOBS];
    const EXT: u64 = BASE + 4 * PAGE as u64;
    const N: usize = 512 - 4;
    #[derive(Clone, Copy)]
    struct Run {
        pa: usize,
        bytes: usize,
    }
    const EMPTY: Run = Run { pa: 0, bytes: 0 };
    static mut RUNS: [[Run; N]; JOBS] = [[EMPTY; N]; JOBS];
    fn flush(i: usize) {
        let tag = ((i + 1) as u64) << 48;
        unsafe {
            asm!("dsb ishst","tlbi aside1is, {}","dsb ish","isb",in(reg)tag,options(nostack));
        }
    }
    fn grow(i: usize, size: usize) -> u64 {
        let n = size.div_ceil(PAGE);
        if n == 0 || n > N {
            return 0;
        }
        let runs = unsafe { &mut *ptr::addr_of_mut!(RUNS[i]) };
        let (mut at, mut gap) = (0, 0);
        while at < N {
            if runs[at].bytes != 0 {
                gap = 0;
                at += runs[at].bytes.div_ceil(PAGE);
                continue;
            }
            gap += 1;
            at += 1;
            if gap == n {
                let first = at - n;
                let Some(pa) = crate::ram::take(n) else {
                    return 0;
                };
                unsafe {
                    (pa as *mut u8).write_bytes(0, n * PAGE);
                    aspace::heap_run(ROOTS[i].load(Acquire), 4 + first, n, Some(pa as u64));
                }
                runs[first] = Run { pa, bytes: size };
                flush(i);
                return EXT + (first * PAGE) as u64;
            }
        }
        0
    }
    fn shrink(i: usize, k: usize) -> bool {
        if k >= N {
            return false;
        }
        let entry = unsafe { &mut *ptr::addr_of_mut!(RUNS[i][k]) };
        let n = entry.bytes.div_ceil(PAGE);
        if n == 0 {
            return false;
        }
        unsafe {
            aspace::heap_run(ROOTS[i].load(Acquire), 4 + k, n, None);
            flush(i);
            crate::ram::give(entry.pa, n);
        }
        *entry = EMPTY;
        true
    }
    pub fn heap_call(i: usize, op: u64, arg: u64, align: u64) -> u64 {
        let map = unsafe { &mut *ptr::addr_of_mut!(MAPS[i]) };
        let base = HEAPS[i].load(Acquire);
        if base == 0 {
            return 0;
        }
        match op {
            30 if arg != 0 && align.is_power_of_two() && align <= PAGE as u64 => {
                match map.reserve(arg as usize, align as usize) {
                    None => grow(i, arg as usize),
                    Some(off) => {
                        unsafe { (base as *mut u8).add(off).write_bytes(0, arg as usize) };
                        HEAP_BASE + off as u64
                    }
                }
            }
            31 if arg >= EXT => {
                u64::from(arg % 4096 == 0 && shrink(i, ((arg - EXT) / 4096) as usize))
            }
            31 => u64::from(
                arg.checked_sub(HEAP_BASE)
                    .is_some_and(|off| map.release(off as usize)),
            ),
            32 => map.free_bytes() as u64,
            33 => {
                let runs = unsafe { &*ptr::addr_of!(RUNS[i]) };
                let used: usize = runs.iter().map(|r| r.bytes.div_ceil(PAGE)).sum();
                ((N - used).min(crate::ram::free()) * PAGE) as u64
            }
            _ => 0,
        }
    }
    fn heap_buffer(i: usize, va: u64, n: usize) -> Option<*mut u8> {
        if va >= EXT {
            let offset = (va - EXT) as usize;
            if offset >= N * PAGE {
                return None;
            }
            let runs = unsafe { &*ptr::addr_of!(RUNS[i]) };
            let k = (0..=offset / PAGE).rev().find(|&k| runs[k].bytes != 0)?;
            let off = offset - k * PAGE;
            return (off.checked_add(n)? <= runs[k].bytes).then(|| (runs[k].pa + off) as *mut u8);
        }
        let off = va.checked_sub(HEAP_BASE)? as usize;
        let map = unsafe { &*ptr::addr_of!(MAPS[i]) };
        let base = HEAPS[i].load(Acquire);
        (base != 0 && map.contains(off, n)).then(|| (base as *mut u8).wrapping_add(off))
    }
    static ROOTS: [AtomicU64; JOBS] = [const { AtomicU64::new(0) }; JOBS];
    static ENTRY: [AtomicU64; JOBS] = [const { AtomicU64::new(0) }; JOBS];

    // Called by CPU0 only, before CPU_ON; the pinned runner may reload after full teardown.
    pub unsafe fn prepare_job(i: usize, image: &[u8], args: &[u8; 256]) {
        let slot = unsafe { Slot::new(i) }.expect("job tables");
        let entry = unsafe { prepare(slot, image, args, &[0; 256]) }.expect("job ELF");
        ROOTS[i].store(slot.root, Release);
        ENTRY[i].store(entry, Release);
    }
    // Runner owns this dormant address space; run_job flushed the previous ASID.
    pub unsafe fn reload_job(i: usize, image: &[u8], args: &[u8; 256]) {
        let entry = unsafe { prepare(job_slot(i), image, args, &[0; 256]) }
            .expect("validated initrd image");
        ENTRY[i].store(entry, Release)
    }
    fn job_slot(i: usize) -> Slot {
        unsafe {
            Slot {
                code: ptr::addr_of_mut!(CODE[i].0).cast(),
                stack: ptr::addr_of_mut!(STACK[i].0).cast(),
                root: ROOTS[i].load(Acquire),
            }
        }
    }
    pub fn job_input(i: usize, addr: u64, len: u64, p: &mut kernel::mail::Packet) -> bool {
        if len <= 256
            && let Some(src) = heap_buffer(i, addr, len as usize)
        {
            unsafe { ptr::copy_nonoverlapping(src, p.data.as_mut_ptr(), len as usize) };
            p.len = len as u16;
            return true;
        }
        let Ok(n) = copy_in(job_slot(i), addr, len, &mut p.data) else {
            return false;
        };
        p.len = n as u16;
        true
    }
    pub fn job_output(i: usize, addr: u64, len: u64, p: &kernel::mail::Packet) -> bool {
        if len >= u64::from(p.len)
            && let Some(dst) = heap_buffer(i, addr, p.len as usize)
        {
            unsafe { ptr::copy_nonoverlapping(p.data.as_ptr(), dst, p.len as usize) };
            return true;
        }
        copy_out(job_slot(i), addr, len, &p.data[..p.len as usize]).is_ok()
    }
    pub fn job_write(i: usize, addr: u64, len: u64) -> u64 {
        let slot = job_slot(i);
        // Never spin on another CPU in the exception path.
        static CONSOLE: AtomicU64 = AtomicU64::new(0);
        if CONSOLE.compare_exchange(0, 1, Acquire, Acquire).is_err() {
            return (-11i64) as u64;
        }
        let result = if len <= 256
            && let Some(src) = heap_buffer(i, addr, len as usize)
        {
            for k in 0..len as usize {
                uart::putb(unsafe { src.add(k).read_volatile() });
            }
            len
        } else {
            write(slot, addr, len)
        };
        CONSOLE.store(0, Release);
        result
    }
    pub unsafe fn run_job(i: usize) -> u64 {
        let entry = ENTRY[i].load(Acquire);
        let root = ROOTS[i].load(Acquire);
        let Some(frame) = crate::heap::RAM.frame() else {
            return 3;
        };
        let pa = frame.address() as u64;
        let saved: u64;
        unsafe {
            asm!("mrs {}, daif","msr daifset,#0xf","ic iallu","dsb ish","isb",out(reg)saved);
            aspace::heap_leaf(root, Some(pa));
            HEAPS[i].store(pa, Release);
            // TCR.AS=0: eight ASID bits. Zero remains the untagged kernel/shell.
            let tag = ((i + 1) as u64) << 48;
            let tagged = root | tag;
            crate::sched::current_root(tagged);
            asm!("dsb ishst","msr ttbr0_el1, {}","isb",in(reg)tagged,options(nostack));
            let result = if crate::secondary::process::stopping(i) {
                4
            } else {
                enter_init(entry, aspace::USER_TEST_LIMIT - 512, ptr::null())
            };
            crate::sched::current_root(0);
            for k in 0..N {
                shrink(i, k);
            }
            HEAPS[i].store(0, Release);
            aspace::heap_leaf(root, None);
            // Switch away before invalidating; publish exit only after all
            // inner-shareable PEs have completed the ASID invalidation.
            asm!("dsb ishst","msr ttbr0_el1, {root}","isb","tlbi aside1is, {tag}","dsb ish","isb",root=in(reg)mmu::default_kernel_ttbr0(),tag=in(reg)tag,options(nostack));
            ptr::addr_of_mut!(MAPS[i]).write(UserMap::new());
            drop(frame);
            asm!("msr daif, {}",in(reg)saved);
            result
        }
    }
}
#[cfg(feature = "smp")]
pub use jobs::*;
