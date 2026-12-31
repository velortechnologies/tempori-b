//! CPU0 owns both slots. A bare PE only borrows ACTIVE while RUNNING.
//! No GIC connection, timer, mail polling or runtime accounting.
use crate::time;
use core::sync::atomic::{
    AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};
use kernel::{
    bsp::{mmu, uart},
    topology::{MAX_CPUS, Plan},
};
mod image;
use image::BareImage;
core::arch::global_asm!(
    include_str!("secondary/runtime.s"),
    exit = const crate::sysno::EXIT,
    cpu_id = const crate::sysno::CPU_ID,
    clock_ns = const crate::sysno::CLOCK_NS,
);
unsafe extern "C" {
    fn secondary_entry(
        state: *const AtomicU64,
        done: *const AtomicU64,
        params: *const AtomicU64,
        restore: u64,
        id: usize,
        online: *const AtomicU64,
    ) -> !;
}
// Immutable from publication of RUN through completion (Release/Acquire).
static PARAMS: [[AtomicU64; 3]; MAX_CPUS] = [const { [const { AtomicU64::new(0) }; 3] }; MAX_CPUS];
static ASSIGNED: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
use core::ptr;
mod lifecycle;
use lifecycle::boot;
pub(crate) use lifecycle::control;
pub(crate) use lifecycle::pinned_pages;
static DONE: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
static WAIT: AtomicU64 = AtomicU64::new(0);

/// CPU0 only before CPU_ON. The role release/acquire publishes every image.
pub unsafe fn prepare(plan: &Plan, args: &[u8], fs: &kernel::ramfs::RamFs<'_>) {
    for id in 1..plan.count {
        if plan.roles[id] == kernel::topology::Role::Bare {
            ASSIGNED[id].store(1, Release);
        }
    }
    let paths = kernel::topology::bare_jobs(plan, args).unwrap();
    let locks = kernel::topology::bare_locks(plan, args).unwrap();
    for (id, path) in paths.into_iter().enumerate() {
        if let Some(path) = path {
            boot(id, path, fs, locks[id]);
        }
    }
    if args
        .split(|b| b.is_ascii_whitespace() || *b == 0)
        .any(|s| s == b"barewait")
    {
        WAIT.store(1, Release);
    }
}
pub(crate) fn assigned(id: usize) -> bool {
    ASSIGNED[id].load(Acquire) != 0
}
pub(crate) fn enter(id: usize, online: &'static AtomicU64) -> ! {
    unsafe {
        secondary_entry(
            &lifecycle::STATE[id],
            &DONE[id],
            PARAMS[id].as_ptr(),
            mmu::default_kernel_ttbr0(),
            id,
            online,
        )
    }
}
pub(super) fn verify(id: usize) {
    uart::puts("smp: bare CPU");
    uart::put_u64_decimal(id as u64);
    if base(id).is_none() {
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
static BASES: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
pub(super) fn base(id: usize) -> Option<usize> {
    let p = BASES.get(id)?.load(Acquire);
    (p != 0).then_some(p as usize)
}
pub(super) fn metric(key: u64, id: usize) -> u64 {
    if key == 7 || key == 14 || key == 15 {
        return lifecycle::metric(id, key);
    }
    let Some(pa) = base(id) else { return 0 };

    // Fixed-size numeric ABI; never follow payload-controlled pointers.
    let i = (key - 8) as usize;
    unsafe { (&*(pa as *const AtomicU64).add(i)).load(Acquire) }
}
