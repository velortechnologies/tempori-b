//! Timestamped UART lines for tasks (`[secs.micros] TASK_ID:`) — stack-only, no heap.
//!
//! After [`enable_async_uart_queue`] (post-`sched::init`), producers only [`try_push`] into the
//! kernel ring; [`drain_uart_step`] serializes to PL011 from idle — the Omnissiah’s decree against
//! UART on the IPC hot path.

use core::mem::MaybeUninit;
use core::sync::atomic::{AtomicBool, Ordering};

use kernel::{async_log, bsp::uart, ipc::Message, ipc::TaskId};

use crate::time;

const PREFIX_CAP: usize = 48;
const MARK_TRUNC: &[u8] = b" [trunc]";

static ASYNC_UART_DRAIN_LIVE: AtomicBool = AtomicBool::new(false);

/// Arm async logging after the scheduler ring exists and [`crate::main::idle_thread_main`] will run.
/// Pre-arm: [`task_puts`] uses synchronous PL011 (boot banner, `ready\n` transition contract).
pub fn enable_async_uart_queue() {
    ASYNC_UART_DRAIN_LIVE.store(true, Ordering::Release);
}

#[inline]
fn async_queue_live() -> bool {
    ASYNC_UART_DRAIN_LIVE.load(Ordering::Acquire)
}

/// Queue overflow counter (drop-newest policy) — reserved for benchmark / lab rites.
#[must_use]
#[allow(dead_code)]
pub fn async_dropped_newest_count() -> u64 {
    async_log::dropped_newest_count()
}

fn push_bytes(buf: &mut [u8], used: &mut usize, bytes: &[u8]) {
    for &b in bytes {
        let remain = buf.len().saturating_sub(*used);
        if remain == 0 {
            return;
        }
        if remain <= MARK_TRUNC.len() {
            let n = remain.min(MARK_TRUNC.len());
            buf[*used..*used + n].copy_from_slice(&MARK_TRUNC[..n]);
            *used += n;
            return;
        }
        buf[*used] = b;
        *used += 1;
    }
}

fn fmt_u64_into(mut n: u64, out: &mut [u8], used: &mut usize) {
    if n == 0 {
        push_bytes(out, used, b"0");
        return;
    }
    let mut tmp = [0u8; 20];
    let mut i = tmp.len();
    while n > 0 {
        i -= 1;
        tmp[i] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    push_bytes(out, used, &tmp[i..]);
}

fn fmt_u16_into(n: u16, out: &mut [u8], used: &mut usize) {
    fmt_u64_into(u64::from(n), out, used);
}

/// Synchronous PL011 path — **only** idle drain and pre-async boot may call this for task lines.
fn sync_uart_timestamped_line(task: TaskId, msg: &str) {
    let ns = time::monotonic_ns();
    let secs = ns / 1_000_000_000;
    let micros = (ns / 1000) % 1_000_000;

    let mut pre = [0u8; PREFIX_CAP];
    let mut u = 0usize;
    push_bytes(&mut pre, &mut u, b"[");
    fmt_u64_into(secs, &mut pre, &mut u);
    push_bytes(&mut pre, &mut u, b".");
    let mut frac = [0u8; 6];
    let mut m = micros;
    for i in (0..6).rev() {
        frac[i as usize] = b'0' + (m % 10) as u8;
        m /= 10;
    }
    push_bytes(&mut pre, &mut u, &frac);
    push_bytes(&mut pre, &mut u, b"] ");
    fmt_u16_into(task.raw(), &mut pre, &mut u);
    push_bytes(&mut pre, &mut u, b": ");

    for i in 0..u {
        uart::putb(pre[i]);
    }
    uart::puts(msg);
}

/// Emit `[secs.micros] TASK_ID:` then `msg` — enqueues when async is live, else UART.
pub fn task_puts(task: TaskId, msg: &str) {
    if async_queue_live() {
        let _queued = async_log::try_push(task.raw(), msg.as_bytes());
        return;
    }
    sync_uart_timestamped_line(task, msg);
}

/// Formats `sender -> receiver: seq\\n` (ASCII) for a delivered [`Message`] — no UART, no queue.
/// Used by test-ipc threads that must route lines through [`kernel::ipc::Message::try_build_uart_log`].
pub(crate) fn ipc_delivered_line_buf<'a>(m: &Message, body: &'a mut [u8; 64]) -> Option<&'a [u8]> {
    let n = usize::min(m.payload_len as usize, 8);
    let mut le = [0u8; 8];
    le[..n].copy_from_slice(&m.payload[..n]);
    let seq = u64::from_le_bytes(le);
    let mut pos = 0usize;
    fmt_u16_into(m.sender.raw(), body, &mut pos);
    push_bytes(body, &mut pos, b" -> ");
    let recv_raw = m.recv_task().map(|t| t.raw()).unwrap_or(0);
    fmt_u16_into(recv_raw, body, &mut pos);
    push_bytes(body, &mut pos, b": ");
    fmt_u64_into(seq, body, &mut pos);
    push_bytes(body, &mut pos, b"\n");
    if pos <= body.len() {
        Some(&body[..pos])
    } else {
        None
    }
}

/// `task_puts(by, "S -> R: seq\\n")` for a delivered [`Message`] — no bare UART numerology.
/// **test-ipc** routes only through [`kernel::ipc::Message::try_build_uart_log`]; this remains for
/// other kernel paths that may log delivered frames without duplicating the formatter.
#[allow(dead_code)]
pub fn task_puts_ipc_delivered(by: TaskId, m: &Message) {
    let mut body = [0u8; 64];
    let Some(slice) = ipc_delivered_line_buf(m, &mut body) else {
        return;
    };
    if async_queue_live() {
        let _queued = async_log::try_push(by.raw(), slice);
    } else if let Ok(s) = core::str::from_utf8(slice) {
        sync_uart_timestamped_line(by, s);
    }
}

/// Pop at most one queued line and write it to UART with a fresh timestamp.
#[must_use]
pub fn drain_uart_step() -> bool {
    let mut slot = MaybeUninit::uninit();
    if !async_log::pop_into(&mut slot) {
        return false;
    }
    let rec = unsafe { slot.assume_init() };
    let tid = TaskId::new(rec.task_raw()).unwrap_or_else(|| TaskId::new(0).unwrap());
    let msg = core::str::from_utf8(rec.payload()).unwrap_or("");
    sync_uart_timestamped_line(tid, msg);
    true
}
