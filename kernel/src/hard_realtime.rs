//! `mode=test-hard-realtime*` harness — `rtos/meetings/rt-1-metrics-and-claims` (histogram bins, raw counter).

use core::arch::asm;
use core::ptr::addr_of_mut;
use core::slice;

use kernel::BootMode;
use kernel::bsp::uart;
use kernel::ipc::{IpcError, Message, TaskId};

#[cfg(board = "rpi5")]
use crate::arch_timer;
use crate::intr_count;
use crate::sched::{self, yield_cpu};
use crate::time;

/// Latency samples (nanoseconds, 0 = on-time / early bucket). Max stage-1 acceptance count.
const MAX_SAMPLES: usize = 100_000;

static mut LAT_BUF: [u64; MAX_SAMPLES] = [0u64; MAX_SAMPLES];

const REQ_SLEEP_NS: u64 = 1000;

/// Histogram bucket definitions — must stay stable across runs (meeting doctrine).
const HIST_LABELS: [&str; 12] = [
    "early_or_on_time",
    "1..99 ns",
    "100..199 ns",
    "200..499 ns",
    "500..999 ns",
    "1..2 us",
    "2..5 us",
    "5..10 us",
    "10..20 us",
    "20..50 us",
    "50..100 us",
    ">100 us",
];

#[inline]
fn hist_bucket(lat_ns: u64) -> usize {
    match lat_ns {
        0 => 0,
        1..=99 => 1,
        100..=199 => 2,
        200..=499 => 3,
        500..=999 => 4,
        1000..=1999 => 5,
        2000..=4999 => 6,
        5000..=9999 => 7,
        10_000..=19_999 => 8,
        20_000..=49_999 => 9,
        50_000..=99_999 => 10,
        _ => 11,
    }
}

fn uart_print_bytes(label: &[u8]) {
    for &b in label {
        uart::putb(b);
    }
}

fn uart_print_u64_dec(v: u64) {
    uart::put_u64_decimal(v);
}

fn uart_print_i64_pct(v: i64) {
    if v < 0 {
        uart::putb(b'-');
        uart_print_u64_dec((-v) as u64);
    } else {
        uart_print_u64_dec(v as u64);
    }
}

fn threshold_ns(phase: &[u8]) -> (u64, u64) {
    if phase == b"idle" {
        (5_000, 20_000)
    } else if phase == b"yield-storm" {
        (10_000, 50_000)
    } else if phase == b"ipc-handoff" {
        (15_000, 50_000)
    } else {
        (15_000, 50_000)
    }
}

fn ipc_iterations() -> usize {
    if cfg!(board = "qemu_virt") {
        500
    } else {
        100_000
    }
}

fn run_sleeper_phase(phase: &[u8], n: usize) {
    let f = time::freq().max(1);
    let quantum_ns = time::counter_ticks_to_ns(1, f).max(1);

    uart_print_bytes(b"\nrt: phase=");
    uart_print_bytes(phase);
    uart_print_bytes(b" samples=");
    uart_print_u64_dec(n as u64);
    uart_print_bytes(b"\n");

    intr_count::reset_arch_timer_intr_count();

    #[cfg(board = "rpi5")]
    {
        uart_print_bytes(b"temporis: rt-cntp phase=");
        uart_print_bytes(phase);
        arch_timer::uart_report_cntp_continuation();
    }

    let t_wall0 = time::monotonic_ns();
    let mut early = 0u64;
    let mut hist = [0u64; 12];
    let mut gt1 = 0u64;
    let mut gt2 = 0u64;
    let mut gt5 = 0u64;
    let mut gt10 = 0u64;
    let mut sum = 0u128;

    for i in 0..n {
        let t0_c = time::counter();
        let delta_ticks = time::ns_interval_to_counter_ticks(REQ_SLEEP_NS, f);
        let deadline_c = t0_c.wrapping_add(delta_ticks);
        let now_ns = time::monotonic_ns();
        let deadline_ns = now_ns.saturating_add(REQ_SLEEP_NS);
        unsafe {
            asm!("svc #1", in("x0") deadline_ns, options(nomem));
        }
        let t1_c = time::counter();
        if t1_c < deadline_c {
            early = early.saturating_add(1);
        }
        let lat_ticks = t1_c.wrapping_sub(deadline_c);
        let lat_ns = time::counter_ticks_to_ns(lat_ticks, f);
        unsafe {
            LAT_BUF[i] = lat_ns;
        }
        let b = hist_bucket(lat_ns);
        hist[b] = hist[b].saturating_add(1);
        sum = sum.saturating_add(u128::from(lat_ns));
        if lat_ns > 1_000 {
            gt1 = gt1.saturating_add(1);
        }
        if lat_ns > 2_000 {
            gt2 = gt2.saturating_add(1);
        }
        if lat_ns > 5_000 {
            gt5 = gt5.saturating_add(1);
        }
        if lat_ns > 10_000 {
            gt10 = gt10.saturating_add(1);
        }
    }

    let irq_phase = intr_count::arch_timer_interrupt_count();

    let t_wall1 = time::monotonic_ns();
    let dur_ns = t_wall1.saturating_sub(t_wall0);

    let sl = unsafe { slice::from_raw_parts_mut(addr_of_mut!(LAT_BUF).cast::<u64>(), n) };
    sl.sort_unstable();
    let min_ns = sl.first().copied().unwrap_or(0);
    let max_ns = sl.last().copied().unwrap_or(0);
    let mean_ns = (sum / (n as u128)) as u64;
    let p99_i = if n == 0 { 0 } else { ((n - 1) * 99) / 100 };
    let p999_i = if n == 0 { 0 } else { ((n - 1) * 999) / 1000 };
    let p99_ns = sl.get(p99_i).copied().unwrap_or(0);
    let p999_ns = sl.get(p999_i).copied().unwrap_or(0);

    uart_print_bytes(b"rt: summary phase=");
    uart_print_bytes(phase);
    uart_print_bytes(b"\n  samples=");
    uart_print_u64_dec(n as u64);
    uart_print_bytes(b" duration_ns=");
    uart_print_u64_dec(dur_ns);
    uart_print_bytes(b"\n  requested_sleep_ns=");
    uart_print_u64_dec(REQ_SLEEP_NS);
    uart_print_bytes(b" cntfrq_hz=");
    uart_print_u64_dec(f);
    uart_print_bytes(b" counter_quantum_ns=");
    uart_print_u64_dec(quantum_ns);
    uart_print_bytes(b"\n  real_timer_irq_fiq_count=");
    uart_print_u64_dec(irq_phase);
    uart_print_bytes(b"\n  early_or_before_deadline_count=");
    uart_print_u64_dec(early);
    uart_print_bytes(b"\n  min_mean_p99_p99.9_max_ns=");
    uart_print_u64_dec(min_ns);
    uart_print_bytes(b" ");
    uart_print_u64_dec(mean_ns);
    uart_print_bytes(b" ");
    uart_print_u64_dec(p99_ns);
    uart_print_bytes(b" ");
    uart_print_u64_dec(p999_ns);
    uart_print_bytes(b" ");
    uart_print_u64_dec(max_ns);
    uart_print_bytes(b"\n  threshold_counts_gt_us: >1us=");
    uart_print_u64_dec(gt1);
    uart_print_bytes(b" >2us=");
    uart_print_u64_dec(gt2);
    uart_print_bytes(b" >5us=");
    uart_print_u64_dec(gt5);
    uart_print_bytes(b" >10us=");
    uart_print_u64_dec(gt10);
    uart_print_bytes(b"\n  histogram (bucket | count | pct*100 | bar)\n");

    for (i, label) in HIST_LABELS.iter().enumerate() {
        let c = hist[i];
        let pct100 = if n > 0 {
            i64::try_from((c * 10_000) / (n as u64)).unwrap_or(0)
        } else {
            0
        };
        uart_print_bytes(b"    ");
        uart_print_bytes(label.as_bytes());
        uart_print_bytes(b" | ");
        uart_print_u64_dec(c);
        uart_print_bytes(b" | ");
        uart_print_i64_pct(pct100);
        uart_print_bytes(b" | ");
        let bar_len = if n > 0 {
            usize::try_from((c * 40) / (n as u64)).unwrap_or(0)
        } else {
            0
        };
        for _ in 0..bar_len {
            uart::putb(b'#');
        }
        uart_print_bytes(b"\n");
    }

    uart_print_bytes(b"  worst_lateness_ns=");
    uart_print_u64_dec(max_ns);
    uart_print_bytes(b"\n");

    let (lim_p99, lim_max) = threshold_ns(phase);
    let pass = p99_ns <= lim_p99 && max_ns <= lim_max;
    if cfg!(board = "qemu_virt") {
        uart_print_bytes(b"  VERDICT: SMOKE_OK (QEMU - timing non-authoritative)\n");
    } else if irq_phase == 0 {
        uart_print_bytes(b"  VERDICT: NOT_AUTHORITATIVE_INTERRUPTS_DISABLED\n");
    } else {
        uart_print_bytes(b"  VERDICT: ");
        if pass {
            uart_print_bytes(b"PASS (Pi5 acceptance table)\n");
        } else {
            uart_print_bytes(b"FAIL (Pi5 acceptance table)\n");
        }
    }
    uart_print_bytes(b"  UART: summary-only (no per-iteration serial in hot path)\n");
    uart_print_bytes(b"  rt4: wake_lateness_p99_max_claim_ns=TBD (fill after Pi baseline)\n");
    uart_print_bytes(b"  rt4: irq_masked_window_max_us_cap=TBD\n");
    uart_print_bytes(b"  rt4: stamp_pair_adjacent_us_cap=20 (test-ipc path only)\n");
}

fn ipc_user_send(msg: &Message) -> Result<(), IpcError> {
    let mut x0 = core::ptr::from_ref(msg) as usize as u64;
    unsafe {
        asm!("svc #3", inlateout("x0") x0);
    }
    IpcError::from_syscall_u64(x0)
}

fn ipc_user_recv(out: &mut Message, from: TaskId) -> Result<(), IpcError> {
    let mut x0 = core::ptr::from_mut(out) as usize as u64;
    let x1 = u64::from(from.raw());
    unsafe {
        asm!("svc #4", inlateout("x0") x0, in("x1") x1);
    }
    IpcError::from_syscall_u64(x0)
}

#[unsafe(no_mangle)]
pub extern "C" fn thread_rt_main() -> ! {
    let (n_idle, n_storm) = match kernel::kernel_boot_mode() {
        /* Meeting: 10k smoke on Pi; QEMU TCG wall-clock explodes on microsleep loops — keep CI fast. */
        BootMode::TestHardRealtimeSmoke => {
            if cfg!(board = "qemu_virt") {
                (1_000, 1_000)
            } else {
                (10_000, 10_000)
            }
        }
        /* Pi 5 acceptance: 100k each; QEMU CI keeps wall-clock bounded (still non-authoritative). */
        BootMode::TestHardRealtime => {
            if cfg!(board = "qemu_virt") {
                (1_000, 1_000)
            } else {
                (100_000, 100_000)
            }
        }
        _ => (1_000, 1_000),
    };

    unsafe {
        sched::rt_set_yield_storm_active(false);
    }
    run_sleeper_phase(b"idle", n_idle);
    unsafe {
        sched::rt_set_yield_storm_active(true);
    }
    run_sleeper_phase(b"yield-storm", n_storm);
    uart_print_bytes(b"\nrt: sleeper suites complete\n");
    loop {
        yield_cpu();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn thread_yield_storm() -> ! {
    loop {
        yield_cpu();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn thread_rt_ipc_a_main() -> ! {
    let tid_a = TaskId::new(1).unwrap();
    let tid_b = TaskId::new(2).unwrap();
    let n = ipc_iterations();
    for i in 0..n {
        let send_c = time::counter();
        let mut payload = [0u8; 16];
        payload[..8].copy_from_slice(&i.to_le_bytes());
        payload[8..].copy_from_slice(&send_c.to_le_bytes());
        let msg = Message::try_build_direct(tid_a, tid_b, &payload).unwrap();
        loop {
            match ipc_user_send(&msg) {
                Ok(()) => break,
                Err(IpcError::SlotBusy) => yield_cpu(),
                Err(_) => yield_cpu(),
            }
        }
        let mut ack = Message::new_zeroed();
        loop {
            match ipc_user_recv(&mut ack, tid_b) {
                Ok(()) => break,
                Err(IpcError::Empty) => yield_cpu(),
                Err(_) => yield_cpu(),
            }
        }
    }
    uart_print_bytes(b"rt: ipc sender rounds complete\n");
    loop {
        yield_cpu();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn thread_rt_ipc_b_main() -> ! {
    let tid_a = TaskId::new(1).unwrap();
    let tid_b = TaskId::new(2).unwrap();
    let n = ipc_iterations();
    let f = time::freq().max(1);
    let quantum_ns = time::counter_ticks_to_ns(1, f).max(1);

    uart_print_bytes(b"\nrt: phase=ipc-handoff samples=");
    uart_print_u64_dec(n as u64);
    uart_print_bytes(b"\n");

    intr_count::reset_arch_timer_intr_count();

    #[cfg(board = "rpi5")]
    {
        uart_print_bytes(b"temporis: rt-cntp phase=ipc-handoff");
        arch_timer::uart_report_cntp_continuation();
    }

    let t_wall0 = time::monotonic_ns();
    let mut early = 0u64;
    let mut hist = [0u64; 12];
    let mut sum = 0u128;
    let mut gt1 = 0u64;
    let mut gt2 = 0u64;
    let mut gt5 = 0u64;
    let mut gt10 = 0u64;

    for i in 0..n {
        let mut m = Message::new_zeroed();
        loop {
            match ipc_user_recv(&mut m, tid_a) {
                Ok(()) => break,
                Err(IpcError::Empty) => yield_cpu(),
                Err(_) => yield_cpu(),
            }
        }
        let recv_c = time::counter();
        let pl = usize::min(m.payload_len as usize, 16);
        let mut le = [0u8; 8];
        let sent_c = if pl >= 16 {
            le.copy_from_slice(&m.payload[8..16]);
            u64::from_le_bytes(le)
        } else {
            0
        };
        let lat_ns = if recv_c < sent_c {
            early = early.saturating_add(1);
            0u64
        } else {
            let lat_ticks = recv_c.wrapping_sub(sent_c);
            time::counter_ticks_to_ns(lat_ticks, f)
        };
        unsafe {
            LAT_BUF[i] = lat_ns;
        }
        let b = hist_bucket(lat_ns);
        hist[b] = hist[b].saturating_add(1);
        sum = sum.saturating_add(u128::from(lat_ns));
        if lat_ns > 1_000 {
            gt1 = gt1.saturating_add(1);
        }
        if lat_ns > 2_000 {
            gt2 = gt2.saturating_add(1);
        }
        if lat_ns > 5_000 {
            gt5 = gt5.saturating_add(1);
        }
        if lat_ns > 10_000 {
            gt10 = gt10.saturating_add(1);
        }
        let ack_seq = (i as u64).to_le_bytes();
        let ack = Message::try_build_direct(tid_b, tid_a, &ack_seq).unwrap();
        loop {
            match ipc_user_send(&ack) {
                Ok(()) => break,
                Err(IpcError::SlotBusy) => yield_cpu(),
                Err(_) => yield_cpu(),
            }
        }
    }

    let irq_phase = intr_count::arch_timer_interrupt_count();

    let t_wall1 = time::monotonic_ns();
    let dur_ns = t_wall1.saturating_sub(t_wall0);

    let sl = unsafe { slice::from_raw_parts_mut(addr_of_mut!(LAT_BUF).cast::<u64>(), n) };
    sl.sort_unstable();
    let min_ns = sl.first().copied().unwrap_or(0);
    let max_ns = sl.last().copied().unwrap_or(0);
    let mean_ns = (sum / (n as u128)) as u64;
    let p99_i = if n == 0 { 0 } else { ((n - 1) * 99) / 100 };
    let p999_i = if n == 0 { 0 } else { ((n - 1) * 999) / 1000 };
    let p99_ns = sl.get(p99_i).copied().unwrap_or(0);
    let p999_ns = sl.get(p999_i).copied().unwrap_or(0);

    uart_print_bytes(b"rt: summary phase=ipc-handoff\n  samples=");
    uart_print_u64_dec(n as u64);
    uart_print_bytes(b" duration_ns=");
    uart_print_u64_dec(dur_ns);
    uart_print_bytes(b"\n  requested_sleep_ns=");
    uart_print_u64_dec(REQ_SLEEP_NS);
    uart_print_bytes(b"\n  cntfrq_hz=");
    uart_print_u64_dec(f);
    uart_print_bytes(b" counter_quantum_ns=");
    uart_print_u64_dec(quantum_ns);
    uart_print_bytes(b"\n  real_timer_irq_fiq_count=");
    uart_print_u64_dec(irq_phase);
    uart_print_bytes(b"\n  early_count=");
    uart_print_u64_dec(early);
    uart_print_bytes(b"\n  min_mean_p99_p99.9_max_ns=");
    uart_print_u64_dec(min_ns);
    uart_print_bytes(b" ");
    uart_print_u64_dec(mean_ns);
    uart_print_bytes(b" ");
    uart_print_u64_dec(p99_ns);
    uart_print_bytes(b" ");
    uart_print_u64_dec(p999_ns);
    uart_print_bytes(b" ");
    uart_print_u64_dec(max_ns);
    uart_print_bytes(b"\n  threshold_counts_gt_us: >1us=");
    uart_print_u64_dec(gt1);
    uart_print_bytes(b" >2us=");
    uart_print_u64_dec(gt2);
    uart_print_bytes(b" >5us=");
    uart_print_u64_dec(gt5);
    uart_print_bytes(b" >10us=");
    uart_print_u64_dec(gt10);
    uart_print_bytes(b"\n  histogram (bucket | count | pct*100 | bar)\n");

    for (i, label) in HIST_LABELS.iter().enumerate() {
        let c = hist[i];
        let pct100 = if n > 0 {
            i64::try_from((c * 10_000) / (n as u64)).unwrap_or(0)
        } else {
            0
        };
        uart_print_bytes(b"    ");
        uart_print_bytes(label.as_bytes());
        uart_print_bytes(b" | ");
        uart_print_u64_dec(c);
        uart_print_bytes(b" | ");
        uart_print_i64_pct(pct100);
        uart_print_bytes(b" | ");
        let bar_len = if n > 0 {
            usize::try_from((c * 40) / (n as u64)).unwrap_or(0)
        } else {
            0
        };
        for _ in 0..bar_len {
            uart::putb(b'#');
        }
        uart_print_bytes(b"\n");
    }
    uart_print_bytes(b"  worst_lateness_ns=");
    uart_print_u64_dec(max_ns);
    uart_print_bytes(b"\n");

    let (lim_p99, lim_max) = threshold_ns(b"ipc-handoff");
    let pass = p99_ns <= lim_p99 && max_ns <= lim_max;
    if cfg!(board = "qemu_virt") {
        uart_print_bytes(b"  VERDICT: SMOKE_OK (QEMU - timing non-authoritative)\n");
    } else if irq_phase == 0 {
        uart_print_bytes(b"  VERDICT: NOT_AUTHORITATIVE_INTERRUPTS_DISABLED\n");
    } else {
        uart_print_bytes(b"  VERDICT: ");
        if pass {
            uart_print_bytes(b"PASS (Pi5 acceptance table)\n");
        } else {
            uart_print_bytes(b"FAIL (Pi5 acceptance table)\n");
        }
    }
    uart_print_bytes(b"  UART: summary-only\n");
    uart_print_bytes(b"  rt4: wake_lateness_p99_max_claim_ns=TBD (fill after Pi baseline)\n");
    uart_print_bytes(b"  rt4: irq_masked_window_max_us_cap=TBD\n");
    uart_print_bytes(b"  rt4: stamp_pair_adjacent_us_cap=20 (test-ipc path only)\n");
    uart_print_bytes(b"rt: ipc receiver finished\n");
    loop {
        yield_cpu();
    }
}
