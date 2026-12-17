//! Single-shot, never scheduled. CPU0 owns the immutable boot images.
//! No GIC connection, timer, mail polling or runtime accounting.
use super::*;
use crate::{el0::BareImage, native};
use core::ptr;
static mut IMAGES: [Option<BareImage>; MAX_CPUS] = [const { None }; MAX_CPUS];
static DONE: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
static WAIT: AtomicU64 = AtomicU64::new(0);

/// CPU0 only before CPU_ON. The role release/acquire publishes every image.
pub unsafe fn prepare(plan: &Plan, args: &[u8], fs: &kernel::ramfs::RamFs<'_>) {
    let paths = kernel::topology::bare_jobs(plan, args).unwrap();
    for (id, path) in paths.into_iter().enumerate() {
        if let Some(path) = path {
            let pa = crate::ram::take(3).expect("bare link pages");
            unsafe { ptr::write_bytes(pa as *mut u8, 0, 12288) };
            let payload = BareImage::load(fs.read(path).expect("missing bare image"), id, pa);
            BASES[id].store(pa as u64, Release);
            unsafe { ptr::addr_of_mut!(IMAGES[id]).write(Some(payload)) };
        }
    }
    if args
        .split(|b| b.is_ascii_whitespace() || *b == 0)
        .any(|s| s == b"barewait")
    {
        WAIT.store(1, Release);
    }
}
fn image(id: usize) -> Option<&'static BareImage> {
    // No writes after boot; an exited payload stays reserved until reset.
    unsafe { (&*ptr::addr_of!(IMAGES[id])).as_ref() }
}
pub(super) fn pinned_pages() -> usize {
    (1..MAX_CPUS)
        .filter_map(image)
        .map(|b| b.pinned_pages() + 3)
        .sum()
}
fn quiet(id: usize) -> bool {
    let ctl: u64;
    let mask: u64;
    unsafe { asm!("mrs {},cntp_ctl_el0","mrs {},daif",out(reg)ctl,out(reg)mask,options(nostack)) }
    pinned(id)
        && ctl & 1 == 0
        && mask & 0xc0 == 0xc0
        && crate::intr_count::arch_timer_interrupt_count() == 0
        && REPORTS[id].ipis.load(Acquire) == 0
}
pub(super) fn enter(id: usize) -> ! {
    unsafe {
        asm!(
            "msr daifset,#0xf",
            "msr cntp_ctl_el0,xzr",
            "msr cntv_ctl_el0,xzr",
            "isb",
            options(nostack)
        )
    }
    if !quiet(id) {
        park()
    }
    ONLINE[id].store(1, Release);
    if let Some(payload) = image(id) {
        let result = unsafe { payload.run() };
        DONE[id].store(if quiet(id) { result } else { 4 }, Release);
    }
    park()
}
pub(super) fn verify(id: usize) {
    uart::puts("smp: bare CPU");
    uart::put_u64_decimal(id as u64);
    if image(id).is_none() {
        uart::puts(" parked\n");
        return;
    }
    if WAIT.load(Acquire) == 0 {
        uart::puts(" assigned\n");
        return;
    }
    let end = time::monotonic_ns() + 2_000_000_000;
    while DONE[id].load(Acquire) == 0 {
        assert!(time::monotonic_ns() < end, "barewait timeout");
        core::hint::spin_loop()
    }
    uart::puts(match DONE[id].load(Acquire) {
        1 => " exit=0 timer=off timer_irqs=0 SGI=0\n",
        2 => " fault contained\n",
        3 => " exit nonzero\n",
        _ => panic!("bare isolation failure"),
    });
}
pub(crate) fn trap(regs: &mut [u64; 20], esr: u64) -> u64 {
    if esr >> 26 != 0x15 || esr & 0xffff != native::GATE {
        return 2;
    }
    let saved: u64;
    unsafe { asm!("mrs {},spsr_el1",out(reg)saved,options(nostack)) }
    if saved & 0xcf != 0xc0 {
        return 4;
    }
    regs[1] = 0;
    regs[0] = match regs[8] {
        6 => return if regs[0] == 0 { 1 } else { 3 },
        26 => time::monotonic_ns(),
        82 => sched::cpu_id() as u64,
        _ => {
            regs[1] = 38;
            native::ENOSYS
        }
    };
    0
}

static BASES: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
pub(super) fn base(id: usize) -> Option<usize> {
    let p = BASES.get(id)?.load(Acquire);
    (p != 0).then_some(p as usize)
}
pub(super) fn metric(key: u64, id: usize) -> u64 {
    let Some(pa) = base(id) else { return 0 };
    if key == 7 {
        return 1 + DONE[id].load(Acquire);
    }
    // Fixed-size numeric ABI; never follow payload-controlled pointers.
    let i = (key - 8) as usize;
    unsafe { (&*(pa as *const AtomicU64).add(i)).load(Acquire) }
}
