//! ARM generic timer EL1 physical: one-shot compare (`CNTP_CVAL_EL0`) plus periodic ceiling.
//! Doctrine: `rtos/meetings/rt-1-metrics-and-claims` — earliest sleeper vs tick cap, not TVAL-only.

use core::arch::asm;

#[cfg(board = "rpi5")]
use kernel::bsp::uart;

use crate::sched;
use crate::time;

#[inline]
fn pure_oneshot_sleepers_on_pi_rt() -> bool {
    #[cfg(board = "rpi5")]
    {
        kernel::pi_rt_measurement_boot(kernel::kernel_boot_mode())
    }
    #[cfg(not(board = "rpi5"))]
    {
        let _ = ();
        false
    }
}

/// Same nominal period as the legacy `CNTP_TVAL_EL0 = 0x10000` tick (~1.2 ms @ 54 MHz).
const PERIOD_TICKS: u64 = 0x10_000;

/// Program the next timer compare: `min(earliest_sleeper, now + PERIOD_TICKS)` in counter space.
pub fn rearm() {
    let now_c = time::counter();
    let now_ns = time::monotonic_ns();
    let freq_hz = time::freq().max(1);
    let periodic_next = now_c.wrapping_add(PERIOD_TICKS);

    // CPU0 benchmark modes still need housekeeping/diagnostic ticks.
    let oneshot = cfg!(any(
        board = "qemu_virt",
        board = "rpi4",
        board = "rpi_zero2w"
    )) && (sched::cpu_id() != 0
        || kernel::kernel_boot_mode() == kernel::BootMode::Regular)
        && !sched::needs_quantum();
    let next_c = if let Some(d_ns) = sched::earliest_sleep_deadline_ns() {
        let wake_c = if d_ns <= now_ns {
            now_c.wrapping_add(1)
        } else {
            let delta_ns = d_ns - now_ns;
            let dt = time::ns_interval_to_counter_ticks(delta_ns, freq_hz);
            now_c.wrapping_add(dt)
        };
        if oneshot || pure_oneshot_sleepers_on_pi_rt() {
            wake_c
        } else {
            wake_c.min(periodic_next)
        }
    } else if oneshot {
        unsafe {
            asm!("msr CNTP_CTL_EL0, xzr", "isb", options(nostack));
        }
        return;
    } else {
        periodic_next
    };

    unsafe {
        asm!(
            "msr CNTP_CTL_EL0, xzr",
            "msr CNTP_CVAL_EL0, {cval}",
            "msr CNTP_CTL_EL0, {enable}",
            enable = in(reg) 1u64,
            cval = in(reg) next_c,
            options(nostack),
        );
        asm!("isb", options(nomem, nostack));
    }
}

#[cfg(board = "rpi5")]
fn put_u64_hex(v: u64) {
    uart::puts("0x");
    for s in (0..16).rev() {
        uart::hex_nibble(((v >> (s * 4)) & 0xf) as u8);
    }
}

#[cfg(board = "rpi5")]
fn read_cntp_triple() -> (u64, u64, u64) {
    let ctl: u64;
    let cval: u64;
    let pct: u64;
    unsafe {
        asm!("mrs {0}, CNTP_CTL_EL0", out(reg) ctl, options(nomem, nostack));
        asm!("mrs {0}, CNTP_CVAL_EL0", out(reg) cval, options(nomem, nostack));
        asm!("mrs {0}, CNTPCT_EL0", out(reg) pct, options(nomem, nostack));
    }
    (ctl, cval, pct)
}

#[cfg(board = "rpi5")]
fn uart_put_cntp_suffix(ctl: u64, cval: u64, pct: u64) {
    uart::puts(" CNTP_CTL_EL0=");
    put_u64_hex(ctl);
    uart::puts(" CNTP_CVAL_EL0=");
    put_u64_hex(cval);
    uart::puts(" CNTPCT_EL0=");
    put_u64_hex(pct);
    uart::puts("\n");
}

/// Post-`rearm` lab line — `rtos/meetings/rt-1-a-gic-etc` (Logis: `CNTP_*` after programming).
#[cfg(board = "rpi5")]
pub fn uart_report_cntp_line(prefix: &[u8]) {
    let (ctl, cval, pct) = read_cntp_triple();
    for &b in prefix {
        uart::putb(b);
    }
    uart_put_cntp_suffix(ctl, cval, pct);
}

/// Continuation only (caller printed its own prefix) — hard-realtime phase-start on Pi5.
#[cfg(all(board = "rpi5", feature = "rt-bench"))]
pub fn uart_report_cntp_continuation() {
    let (ctl, cval, pct) = read_cntp_triple();
    uart_put_cntp_suffix(ctl, cval, pct);
}
