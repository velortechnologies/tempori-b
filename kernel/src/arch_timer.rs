//! ARM generic timer EL1 physical: one-shot compare (`CNTP_CVAL_EL0`) plus periodic ceiling.
//! Doctrine: `rtos/meetings/rt-1-metrics-and-claims` — earliest sleeper vs tick cap, not TVAL-only.

use core::arch::asm;

use crate::sched;
use crate::time;

/// Same nominal period as the legacy `CNTP_TVAL_EL0 = 0x10000` tick (~1.2 ms @ 54 MHz).
const PERIOD_TICKS: u64 = 0x10_000;

/// Program the next timer compare: `min(earliest_sleeper, now + PERIOD_TICKS)` in counter space.
pub fn rearm() {
    let now_c = time::counter();
    let now_ns = time::monotonic_ns();
    let freq_hz = time::freq().max(1);
    let periodic_next = now_c.wrapping_add(PERIOD_TICKS);

    let next_c = if let Some(d_ns) = sched::earliest_sleep_deadline_ns() {
        let wake_c = if d_ns <= now_ns {
            now_c.wrapping_add(1)
        } else {
            let delta_ns = d_ns - now_ns;
            let dt = time::ns_interval_to_counter_ticks(delta_ns, freq_hz);
            now_c.wrapping_add(dt)
        };
        wake_c.min(periodic_next)
    } else {
        periodic_next
    };

    unsafe {
        asm!(
            "msr CNTP_CTL_EL0, xzr",
            "msr CNTP_CVAL_EL0, {cval}",
            "mov w0, #1",
            "msr CNTP_CTL_EL0, x0",
            cval = in(reg) next_c,
            options(nostack),
        );
        asm!("isb", options(nomem, nostack));
    }
}
