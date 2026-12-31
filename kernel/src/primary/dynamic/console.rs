//! Single synchronous CPU0 caller to dynamic PID 0. No user VA crosses.
use super::*;
use kernel::bridge::Bridge;
pub(crate) static ENABLE: A = A::new(0);
static BRIDGE: Bridge = Bridge::new();
const TIMEOUT_NS: u64 = 5_000_000_000;
pub(super) fn ready() -> bool {
    BRIDGE.posted()
        || DIR
            .iter()
            .enumerate()
            .skip(1)
            .any(|(i, r)| r.state.load(Acquire) == DONE && leader(i))
}
/// Indicates whether task `i` answers the boot shell.
pub(super) fn serves(i: usize) -> bool {
    i == 0 && ENABLE.load(Acquire) != 0
}
/// Serves `CONSOLE_REPLY` with the reply in `value`, and `CONSOLE_NEXT` with its deadline there.
pub(super) fn service(i: usize, op: u64, value: u64) -> Result<u64, u64> {
    if !serves(i) {
        return Err(8);
    }
    if op == super::sysno::CONSOLE_REPLY {
        return if BRIDGE.answer(value) { Ok(0) } else { Err(3) };
    }
    loop {
        wait(i, Block::Console, value)?;
        if let Some(request) = BRIDGE.claim() {
            return Ok(request);
        }
        // High bit is kernel-only: spontaneous child exit.
        for (k, r) in DIR.iter().enumerate().skip(1) {
            if r.state.load(Acquire) == DONE && leader(k) {
                return Ok((1 << 63) | r.pid.load(Acquire));
            }
        }
        // The caller withdrew its request after the wakeup.
    }
}
/// Sends `cmd` to PID 0 and waits for the reply. One deadline covers both a late
/// reply to an earlier request and this one.
pub(crate) fn rpc(cmd: u64) -> u64 {
    if ENABLE.load(Acquire) == 0 || cmd > 255 {
        return native::ENOSYS;
    }
    const TIMED_OUT: u64 = (-110i64) as u64;
    let end = time::monotonic_ns() + TIMEOUT_NS;
    let expired = || time::monotonic_ns() >= end || RESULTS[0].load(Acquire) != 0;
    while !BRIDGE.post(cmd) {
        if expired() {
            return TIMED_OUT;
        }
        core::hint::spin_loop()
    }
    poke(0);
    loop {
        if let Some(value) = BRIDGE.take() {
            return value;
        }
        if expired() {
            return BRIDGE.give_up().unwrap_or(TIMED_OUT);
        }
        core::hint::spin_loop()
    }
}
pub(crate) fn finish() -> bool {
    if ENABLE.load(Acquire) == 0 {
        return true;
    }
    let _ = rpc(255);
    let end = time::monotonic_ns() + TIMEOUT_NS;
    while RESULTS[0].load(Acquire) == 0 {
        if time::monotonic_ns() >= end {
            return false;
        }
    }
    ENABLE.store(0, Release);
    RESULTS[0].load(Acquire) == 1
}
