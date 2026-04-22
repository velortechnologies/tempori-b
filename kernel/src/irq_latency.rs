//! RT-3: timer IRQ latency harness (`mode=test-irq-latency`) — `rtos/meetings/rt-3-irq-latency`.
//! Samples live in BSS; UART runs only after the run completes.

use core::arch::asm;
use core::ptr::{addr_of_mut, read_volatile, write_volatile};

use kernel::bsp::uart;

use crate::intr_count;
use crate::time;

/// Pi 5 authority count; QEMU smoke uses a shorter run (TCG wall-clock).
#[cfg(board = "qemu_virt")]
pub const SAMPLE_CAP: usize = 64;
#[cfg(not(board = "qemu_virt"))]
pub const SAMPLE_CAP: usize = 512;

#[derive(Clone, Copy)]
struct Sample {
    deadline_cval: u64,
    irq_entry_pct: u64,
    irq_exit_pct: u64,
    resume_pct: u64,
}

static mut SAMPLES: [Sample; SAMPLE_CAP] = [Sample {
    deadline_cval: 0,
    irq_entry_pct: 0,
    irq_exit_pct: 0,
    resume_pct: 0,
}; SAMPLE_CAP];

/// Set immediately before `svc #1` sleep; cleared after a completed sample is stamped.
static mut ARM_CAPTURE: u8 = 0;
/// Fully completed samples (IRQ + resume stamped).
static mut COMPLETED_COUNT: usize = 0;
/// IRQ wrote delivery fields; thread must still stamp `resume_pct`.
static mut AWAITING_RESUME: u8 = 0;

#[inline]
pub fn arm_capture() {
    unsafe {
        write_volatile(addr_of_mut!(ARM_CAPTURE), 1);
    }
}

#[inline]
fn capture_armed() -> bool {
    unsafe { read_volatile(addr_of_mut!(ARM_CAPTURE)) != 0 }
}

#[inline]
fn disarm_capture() {
    unsafe {
        write_volatile(addr_of_mut!(ARM_CAPTURE), 0);
    }
}

/// IRQ / mirrored `svc #2` path: `deadline_cval` / `irq_entry_pct` before [`crate::sched::on_timer_tick_with_now`].
///
/// `now_ns` must match the snapshot passed to [`crate::sched::on_timer_tick_with_now`] for this IRQ.
#[inline]
pub fn irq_begin_record(deadline_cval: u64, irq_entry_pct: u64, now_ns: u64) -> bool {
    if !capture_armed() {
        return false;
    }
    if !crate::sched::irq_latency_thread1_sleeping() {
        return false;
    }
    let w = crate::sched::irq_latency_thread1_wake_at();
    if w == u64::MAX {
        return false;
    }
    if now_ns < w {
        return false;
    }
    unsafe {
        if COMPLETED_COUNT >= SAMPLE_CAP || AWAITING_RESUME != 0 {
            return false;
        }
        let slot = COMPLETED_COUNT;
        let p = addr_of_mut!(SAMPLES).cast::<Sample>().add(slot);
        (*p).deadline_cval = deadline_cval;
        (*p).irq_entry_pct = irq_entry_pct;
        (*p).irq_exit_pct = 0;
        (*p).resume_pct = 0;
        write_volatile(addr_of_mut!(AWAITING_RESUME), 1);
    }
    true
}

#[inline]
pub fn irq_finish_record(irq_exit_pct: u64) {
    unsafe {
        if AWAITING_RESUME == 0 {
            return;
        }
        let slot = COMPLETED_COUNT;
        let p = addr_of_mut!(SAMPLES).cast::<Sample>().add(slot);
        (*p).irq_exit_pct = irq_exit_pct;
    }
}

/// First instructions after the measurement thread returns from `svc #1` sleep.
#[inline]
pub fn thread_stamp_resume() {
    let pct: u64;
    unsafe {
        asm!("mrs {0}, CNTPCT_EL0", out(reg) pct, options(nomem, nostack));
    }
    unsafe {
        if AWAITING_RESUME == 0 {
            return;
        }
        let slot = COMPLETED_COUNT;
        let p = addr_of_mut!(SAMPLES).cast::<Sample>().add(slot);
        (*p).resume_pct = pct;
        COMPLETED_COUNT = COMPLETED_COUNT.saturating_add(1);
        write_volatile(addr_of_mut!(AWAITING_RESUME), 0);
    }
    disarm_capture();
}

#[inline]
pub fn samples_done() -> bool {
    unsafe { COMPLETED_COUNT >= SAMPLE_CAP }
}

fn ticks_sub(a: u64, b: u64) -> u64 {
    a.wrapping_sub(b)
}

fn sort_u64_slice(buf: &mut [u64]) {
    buf.sort_unstable();
}

fn percentile_sorted(sorted: &[u64], p_percent: u64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let n = sorted.len();
    if n == 1 {
        return sorted[0];
    }
    let idx = ((n - 1) * usize::try_from(p_percent).unwrap_or(0)) / 100;
    sorted[idx.min(n - 1)]
}

fn mean_u64(vals: &[u64]) -> u64 {
    if vals.is_empty() {
        return 0;
    }
    let sum: u128 = vals.iter().map(|&v| u128::from(v)).sum();
    u64::try_from(sum / u128::from(vals.len() as u64)).unwrap_or(u64::MAX)
}

fn uart_print_bytes(s: &[u8]) {
    for &b in s {
        uart::putb(b);
    }
}

fn uart_line(label: &[u8]) {
    uart_print_bytes(label);
    uart::puts("\n");
}

fn uart_kv_u64(key: &[u8], v: u64) {
    uart_print_bytes(key);
    uart::put_u64_decimal(v);
    uart::puts("\n");
}

fn uart_kv_ticks_ns(key: &[u8], ticks: u64, freq: u64) {
    let ns = time::counter_ticks_to_ns(ticks, freq);
    uart_print_bytes(key);
    uart::puts(" ticks=");
    uart::put_u64_decimal(ticks);
    uart::puts(" ns~=");
    uart::put_u64_decimal(ns);
    uart::puts("\n");
}

/// One summary block: delivery (`deadline_cval` → IRQ entry), wake stretch (IRQ entry → resumed thread).
pub fn print_summary_and_park() {
    let f = time::freq().max(1);
    let n = unsafe { COMPLETED_COUNT.min(SAMPLE_CAP) };
    if n == 0 {
        uart_line(b"irq-latency: no samples (driver never woke or predicate never matched)");
        uart_kv_u64(
            b"irq-latency: arch_timer_interrupt_count_total=",
            intr_count::arch_timer_interrupt_count(),
        );
        loop {
            unsafe {
                asm!("wfi", options(nomem, nostack));
            }
        }
    }

    let mut scratch = [0u64; SAMPLE_CAP];
    let cap = n.min(scratch.len());

    uart_line(b"irq-latency: RT-3 summary (Omnissiah measures; incense forbidden)");

    uart_kv_u64(b"irq-latency: samples=", u64::try_from(n).unwrap_or(0));

    #[cfg(board = "qemu_virt")]
    uart_line(b"irq-latency: board=qemu-virt (QEMU/TCG comparison artifact; Pi 5 is authority)");
    #[cfg(board = "qemu_virt")]
    uart_line(
        b"irq-latency: qemu_caveat=RT-3 stamps also run on idle svc#2 path when PPI IRQ is sparse (TCG)",
    );
    #[cfg(board = "rpi5")]
    uart_line(b"irq-latency: board=rpi5 (authoritative for this rite)");

    uart_line(
        b"irq-latency: timer=arch CNTP_CVAL_EL0 one-shot vs min(earliest_sleeper,periodic) rearm",
    );
    uart_line(
        b"irq-latency: delivery = CNTPCT_EL0@irq_dispatch_pre_on_timer_tick - CNTP_CVAL_EL0@same",
    );
    uart_line(b"irq-latency: wake_to_thread = CNTPCT_EL0@thread_resume - CNTPCT_EL0@irq_entry");

    #[cfg(board = "rpi5")]
    uart_line(
        b"irq-latency: timer_PPI_path=GIC-400_Group1_IRQ (IGROUPR0=all-1, GICC_IAR acknowledge)",
    );
    #[cfg(board = "qemu_virt")]
    uart_line(
        b"irq-latency: timer_PPI_path=GICv3_Group1NS_ICC_IAR1_EL1 (see bsp/qemu_virt/gic.rs)",
    );

    let base = addr_of_mut!(SAMPLES).cast::<Sample>();
    for i in 0..cap {
        unsafe {
            let s = &*base.add(i);
            scratch[i] = ticks_sub(s.irq_entry_pct, s.deadline_cval);
        }
    }
    sort_u64_slice(&mut scratch[..cap]);
    let min_d = scratch[0];
    let max_d = scratch[cap - 1];
    let p99_d = percentile_sorted(&scratch[..cap], 99u64);
    let mean_d = mean_u64(&scratch[..cap]);
    uart::puts("irq-latency: delivery_ticks min=");
    uart::put_u64_decimal(min_d);
    uart::puts(" mean=");
    uart::put_u64_decimal(mean_d);
    uart::puts(" p99=");
    uart::put_u64_decimal(p99_d);
    uart::puts(" max=");
    uart::put_u64_decimal(max_d);
    uart::puts("\n");
    uart_kv_ticks_ns(b"irq-latency: delivery (representative mean)", mean_d, f);

    for i in 0..cap {
        unsafe {
            let s = &*base.add(i);
            scratch[i] = ticks_sub(s.resume_pct, s.irq_entry_pct);
        }
    }
    sort_u64_slice(&mut scratch[..cap]);
    let min_w = scratch[0];
    let max_w = scratch[cap - 1];
    let p99_w = percentile_sorted(&scratch[..cap], 99u64);
    let mean_w = mean_u64(&scratch[..cap]);
    uart::puts("irq-latency: wake_to_thread_ticks min=");
    uart::put_u64_decimal(min_w);
    uart::puts(" mean=");
    uart::put_u64_decimal(mean_w);
    uart::puts(" p99=");
    uart::put_u64_decimal(p99_w);
    uart::puts(" max=");
    uart::put_u64_decimal(max_w);
    uart::puts("\n");
    uart_kv_ticks_ns(
        b"irq-latency: wake_to_thread (representative mean)",
        mean_w,
        f,
    );

    uart_line(
        b"irq-latency: logger=async_uart_queue (idle drains); no per-sample UART in IRQ path",
    );
    uart_line(b"irq-latency: VERDICT=COMPLETE");

    loop {
        unsafe {
            asm!("wfi", options(nomem, nostack));
        }
    }
}

/// Measurement driver (thread 1): `svc #1` sleep aligned with published `CNTP_CVAL_EL0` expectation.
#[unsafe(no_mangle)]
pub extern "C" fn thread_irq_latency_main() -> ! {
    /* 50 ms: long enough vs periodic rearm; short enough for QEMU smoke wall-clock. */
    const DELTA_NS: u64 = 50_000_000;
    loop {
        let now_ns = time::monotonic_ns();
        let deadline_ns = now_ns.saturating_add(DELTA_NS);
        arm_capture();
        unsafe {
            asm!("svc #1", in("x0") deadline_ns, options(nomem));
        }
        thread_stamp_resume();
        if samples_done() {
            print_summary_and_park();
        }
    }
}
