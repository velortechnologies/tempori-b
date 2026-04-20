//! Timestamped UART lines for tasks (`[secs.micros] TASK_ID:`) — stack-only, no heap.

use kernel::{bsp::uart, ipc::Message, ipc::TaskId};

use crate::time;

const PREFIX_CAP: usize = 48;
const MARK_TRUNC: &[u8] = b" [trunc]";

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

/// Emit `[secs.micros] TASK_ID:` then `msg` on UART (CRLF via `uart::puts` path for suffix only —
/// prefix is raw bytes then we call `uart::puts` for the string tail).
pub fn task_puts(task: TaskId, msg: &str) {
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

/// `task_puts(by, "S -> R: seq\\n")` for a delivered [`Message`] — no bare UART numerology.
pub fn task_puts_ipc_delivered(by: TaskId, m: &Message) {
    let n = usize::min(m.payload_len as usize, 8);
    let mut le = [0u8; 8];
    le[..n].copy_from_slice(&m.payload[..n]);
    let seq = u64::from_le_bytes(le);
    let mut body = [0u8; 64];
    let mut pos = 0usize;
    fmt_u16_into(m.sender.raw(), &mut body, &mut pos);
    push_bytes(&mut body, &mut pos, b" -> ");
    fmt_u16_into(m.receiver.raw(), &mut body, &mut pos);
    push_bytes(&mut body, &mut pos, b": ");
    fmt_u64_into(seq, &mut body, &mut pos);
    push_bytes(&mut body, &mut pos, b"\n");
    if let Ok(s) = core::str::from_utf8(&body[..pos]) {
        task_puts(by, s);
    }
}
