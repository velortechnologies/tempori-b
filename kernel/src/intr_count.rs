//! Arch-timer PPI delivery tally — `rtos/meetings/rt-1-a-gic-etc` (proof on serial, not faith).

use crate::sched::interrupt_counter;
use core::ptr::{read_volatile, write_volatile};
// CPU-local volatile accesses avoid exclusive RMW on early Pi mappings.
#[inline]
#[cfg(feature = "rt-bench")]
pub fn reset_arch_timer_intr_count() {
    unsafe {
        write_volatile(interrupt_counter(), 0);
    }
}

#[inline]
pub fn note_arch_timer_interrupt() {
    unsafe {
        let p = interrupt_counter();
        let v = read_volatile(p);
        write_volatile(p, v.wrapping_add(1));
    }
}

#[inline]
pub fn arch_timer_interrupt_count() -> u64 {
    unsafe { read_volatile(interrupt_counter()) }
}
