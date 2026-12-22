//! Single synchronous CPU0 caller to dynamic PID 0. No user VA crosses.
use super::*;
pub(crate) static ENABLE: A = A::new(0);
static REQUEST: A = A::new(0);
static RESULT: A = A::new(0);
static PHASE: A = A::new(0); // idle / posted / claimed / replied / timed out
pub(super) fn ready() -> bool {
    PHASE.load(Acquire) == 1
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
pub(super) fn service(i: usize, op: u64, value: u64) -> Result<u64, u64> {
    if !serves(i) {
        return Err(8);
    }
    if op == super::sysno::CONSOLE_REPLY {
        RESULT.store(value, Relaxed);
        PHASE
            .compare_exchange(2, 3, Release, Relaxed)
            .map_err(|_| 3u64)?;
        return Ok(0);
    }
    wait(i, Block::Console, NONE)?;
    if PHASE.compare_exchange(1, 2, AcqRel, Acquire).is_ok() {
        return Ok(REQUEST.load(Acquire));
    }
    // High bit is kernel-only: spontaneous child exit.
    for (k, r) in DIR.iter().enumerate().skip(1) {
        if r.state.load(Acquire) == DONE && leader(k) {
            return Ok((1 << 63) | r.pid.load(Acquire));
        }
    }
    Err(3)
}
pub(crate) fn rpc(cmd: u64) -> u64 {
    if ENABLE.load(Acquire) == 0 || cmd > 255 || PHASE.load(Acquire) != 0 {
        return native::ENOSYS;
    }
    REQUEST.store(cmd, Relaxed);
    PHASE.store(1, Release);
    poke(0);
    let end = time::monotonic_ns() + 5_000_000_000;
    loop {
        if PHASE.load(Acquire) == 3 {
            let value = RESULT.load(Acquire);
            PHASE.store(0, Release);
            return value;
        }
        if time::monotonic_ns() >= end || RESULTS[0].load(Acquire) != 0 {
            PHASE.store(4, Release);
            return (-110i64) as u64;
        }
        core::hint::spin_loop()
    }
}
pub(crate) fn finish() -> bool {
    if ENABLE.load(Acquire) == 0 {
        return true;
    }
    let _ = rpc(255);
    let end = time::monotonic_ns() + 5_000_000_000;
    while RESULTS[0].load(Acquire) == 0 {
        if time::monotonic_ns() >= end {
            return false;
        }
    }
    ENABLE.store(0, Release);
    RESULTS[0].load(Acquire) == 1
}
