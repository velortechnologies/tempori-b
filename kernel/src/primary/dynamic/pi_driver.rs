//! Only the USB controller is available to the Pi 4 USB profile.
use super::*;
pub(crate) static ENABLE: A = A::new(0);
static OWNER: A = A::new(NONE);
pub(super) fn device(pid: u64) -> Option<u64> {
    (pid != NONE && OWNER.load(Acquire) == pid).then_some(kernel::driver_policy::USB)
}
pub(super) fn cleanup(i: usize) {
    let pid = DIR[i].pid.load(Acquire);
    let _ = OWNER.compare_exchange(pid, NONE, AcqRel, Acquire);
}
pub(crate) fn leases() -> u64 {
    (OWNER.load(Acquire) != NONE) as u64
}
pub(super) fn call(i: usize, op: u64, pid: u64, dev: u64) -> Result<u64, u64> {
    if i != 0
        || op != sysno::DRIVER_GRANT
        || dev != kernel::driver_policy::USB
        || ENABLE.load(Acquire) != 1
    {
        return Err(8);
    }
    let _g = transaction();
    let j = index(pid);
    if !live(pid) || !leader(j) || shm::closed(pid) || stopping(j) {
        return Err(3);
    }
    kernel::driver_policy::grant(
        i,
        pid,
        DIR[j].held.load(Acquire) != 0,
        dev,
        device(pid).is_some(),
    )?;
    OWNER
        .compare_exchange(NONE, pid, AcqRel, Acquire)
        .map_err(|_| 2u64)?;
    Ok(0)
}
