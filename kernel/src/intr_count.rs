//! Arch-timer PPI delivery tally — `rtos/meetings/rt-1-a-gic-etc` (proof on serial, not faith).

use core::cell::UnsafeCell;
use core::ptr::{read_volatile, write_volatile};

/// Pi 5 lab: AArch64 atomic RMW (`ldaxr`/`stlxr`) can data-abort in this stage-0 image, same
/// failure mode documented for the scheduler tick counter. This is single-core, so volatile
/// `ldr`/`str` is the correct small hammer for proof telemetry.
struct VolatileIntrCounter(UnsafeCell<u64>);

unsafe impl Sync for VolatileIntrCounter {}

impl VolatileIntrCounter {
    const fn new() -> Self {
        Self(UnsafeCell::new(0))
    }

    fn ptr(&self) -> *mut u64 {
        self.0.get()
    }
}

static ARCH_TIMER_INTR_COUNT: VolatileIntrCounter = VolatileIntrCounter::new();

#[inline]
#[cfg(feature = "rt-bench")]
pub fn reset_arch_timer_intr_count() {
    unsafe {
        write_volatile(ARCH_TIMER_INTR_COUNT.ptr(), 0);
    }
}

#[inline]
pub fn note_arch_timer_interrupt() {
    unsafe {
        let p = ARCH_TIMER_INTR_COUNT.ptr();
        let v = read_volatile(p);
        write_volatile(p, v.wrapping_add(1));
    }
}

#[inline]
pub fn arch_timer_interrupt_count() -> u64 {
    unsafe { read_volatile(ARCH_TIMER_INTR_COUNT.ptr()) }
}
