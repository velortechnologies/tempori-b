//! Single manager, one pinned EL1 runner per reusable slot. Manager alone
//! publishes START and reaps DONE; runner alone publishes completion.
use super::*;
use core::sync::atomic::Ordering::{AcqRel, SeqCst};
const FREE: u64 = 0;
const START: u64 = 1;
const RUN: u64 = 2;
const STOP: u64 = 3;
const DONE: u64 = 4;
const CLEANING: u64 = 5;
const INVALID: u64 = 3;
const BUSY: u64 = 2;
const MANAGER: usize = 0;
struct Child {
    // A non-transferable signal capability, bound to the entire destination PID.
    signal_to: AtomicU64,
    // Serialize peer delivery with slot recycling, never held over a switch.
    gate: AtomicU64,
    state: AtomicU64,
    pid: AtomicU64,
    arg: AtomicU64,
    result: AtomicU64,
    pending: AtomicU64,
    mask: AtomicU64,
    image: AtomicU64,
    len: AtomicU64,
    path: core::cell::UnsafeCell<[u8; 256]>,
}
// SAFETY: boot CPU initializes path before publishing COUNT. Immutable thereafter.
unsafe impl Sync for Child {}
static COUNT: AtomicU64 = AtomicU64::new(0);
static SLOTS: [Child; JOBS] = [const {
    Child {
        signal_to: AtomicU64::new(0),
        gate: AtomicU64::new(0),
        state: AtomicU64::new(FREE),
        pid: AtomicU64::new(0),
        arg: AtomicU64::new(0),
        result: AtomicU64::new(0),
        pending: AtomicU64::new(0),
        mask: AtomicU64::new(0),
        image: AtomicU64::new(0),
        len: AtomicU64::new(0),
        path: core::cell::UnsafeCell::new([0; 256]),
    }
}; JOBS];
pub(super) fn enabled() -> bool {
    COUNT.load(Acquire) > 0
}
pub(super) fn boot(count: usize) {
    assert!(count > 1);
    COUNT.store(count as u64, Release)
}
// SAFETY: image belongs to the immutable, permanently reserved initrd.
pub(super) unsafe fn register(i: usize, path: &[u8], image: &[u8]) {
    let s = &SLOTS[i];
    unsafe { (&mut *s.path.get())[..path.len()].copy_from_slice(path) }
    s.image.store(image.as_ptr() as u64, Release);
    s.len.store(image.len() as u64, Release);
}
fn poke(i: usize) {
    notify(ROUTE[i].load(Acquire) as usize / 4);
}
pub(crate) fn stopping(i: usize) -> bool {
    enabled() && i != MANAGER && SLOTS[i].state.load(Acquire) == STOP
}
pub(super) fn ready(i: usize, src: usize) -> bool {
    if i == MANAGER {
        return SLOTS[src].state.load(Acquire) == DONE;
    }
    let s = &SLOTS[i];
    let state = s.state.load(Acquire);
    state == START
        || state == STOP
        || RESULTS[0].load(Acquire) != 0
        || (state == RUN && s.pending.load(Acquire) & s.mask.load(Acquire) != 0)
}
fn park_until(src: usize, d: u64) {
    mail::wait_task(TaskId::new(src as u16).unwrap(), d)
}
pub(super) fn shutdown() {
    for (i, s) in SLOTS
        .iter()
        .enumerate()
        .take(COUNT.load(Acquire) as usize)
        .skip(1)
    {
        let _ = s.state.fetch_update(AcqRel, Acquire, |v| {
            matches!(v, START | RUN).then_some(STOP)
        });
        poke(i)
    }
}
pub(super) fn runner(i: usize) {
    let s = &SLOTS[i];
    loop {
        if RESULTS[0].load(Acquire) != 0 {
            return;
        }
        if !matches!(s.state.load(Acquire), START | STOP) {
            park_until(0, u64::MAX);
            continue;
        }
        let mut args = [0; 256];
        args[..8].copy_from_slice(&s.arg.load(Acquire).to_le_bytes());
        let image = unsafe {
            core::slice::from_raw_parts(
                s.image.load(Acquire) as *const u8,
                s.len.load(Acquire) as usize,
            )
        };
        EXIT_CODE[i].store(0, Release);
        unsafe { crate::el0::reload_job(i, image, &args) };
        let status = if s
            .state
            .compare_exchange(START, RUN, AcqRel, Acquire)
            .is_ok()
        {
            unsafe { crate::el0::run_job(i) }
        } else {
            4
        };
        let end = s.state.swap(CLEANING, AcqRel);
        s.signal_to.store(0, Release);
        let result = if end == STOP {
            2u64 << 32
        } else if status == 1 {
            EXIT_CODE[i].load(Acquire) as u32 as u64
        } else {
            1u64 << 32
        };
        s.mask.store(0, Release);
        s.pending.store(0, Release);
        s.result.store(result, Release);
        s.state.store(DONE, Release);
        poke(0)
    }
}
fn spawn(a: u64, b: u64, arg: u64, target: u64) -> Result<u64, u64> {
    if target != 0 {
        let dest = &SLOTS[(target & 3) as usize];
        if dest.pid.load(Acquire) != target || !matches!(dest.state.load(Acquire), START | RUN) {
            return Err(INVALID);
        }
    }
    let mut p = Packet::EMPTY;
    if b == 0
        || b > 255
        || !crate::el0::job_input(0, a, b, &mut p)
        || p.data[..b as usize].contains(&0)
    {
        return Err(INVALID);
    }
    let mut err = INVALID;
    for (i, s) in SLOTS
        .iter()
        .enumerate()
        .take(COUNT.load(Acquire) as usize)
        .skip(1)
    {
        if unsafe { &*s.path.get() } != &p.data {
            continue;
        }
        err = BUSY;
        if s.state.load(Acquire) != FREE {
            continue;
        }
        let pid = s.pid.load(Acquire).checked_add(4).ok_or(BUSY)? | i as u64;
        if s.gate.compare_exchange(0, 1, AcqRel, Acquire).is_err() {
            continue;
        }
        s.pid.store(pid, Release);
        s.signal_to.store(target, Release);
        s.arg.store(arg, Release);
        s.pending.store(0, Release);
        s.state.store(START, Release);
        s.gate.store(0, Release);
        poke(i);
        return Ok(pid);
    }
    Err(err)
}
pub(super) fn invoke(i: usize, op: u64, a: u64, b: u64, c: u64, d: u64) -> Result<u64, u64> {
    if !enabled() {
        return Err(DENIED);
    }
    if op == 55 {
        return Ok(SLOTS[i].pid.load(Acquire));
    }
    if op == 54 && i != 0 {
        let s = &SLOTS[i];
        if a == 0 {
            return Err(INVALID);
        }
        s.mask.store(a, SeqCst);
        loop {
            if stopping(i) {
                return Err(CANCELLED);
            }
            let bits = s.pending.fetch_and(!a, AcqRel) & a;
            if bits != 0 {
                return Ok(bits);
            }
            if time::monotonic_ns() >= b {
                return Err(TIMEOUT);
            }
            park_until(0, b)
        }
    }
    if i != 0 && op == 53 && a != 0 && SLOTS[i].signal_to.load(Acquire) == a {
        let j = (a & 3) as usize;
        let s = &SLOTS[j];
        if s.gate.compare_exchange(0, 1, AcqRel, Acquire).is_err() {
            return Err(BUSY);
        }
        let live =
            b != 0 && s.pid.load(Acquire) == a && matches!(s.state.load(Acquire), START | RUN);
        if live {
            s.pending.fetch_or(b, AcqRel);
        }
        s.gate.store(0, Release);
        if !live {
            return Err(INVALID);
        }
        poke(j);
        return Ok(0);
    }
    // The boot-granted supervisor right is non-transferable. A PID alone
    // never confers authority; no child is an issuer or a static IPC peer.
    if i != 0 {
        return Err(DENIED);
    }
    if op == 50 {
        return spawn(a, b, c, d);
    }
    let j = (a & 3) as usize;
    let s = &SLOTS[j];
    if j == 0 || s.pid.load(Acquire) != a || s.state.load(Acquire) == FREE {
        return Err(INVALID);
    }
    match op {
        51 => {
            s.state
                .fetch_update(AcqRel, Acquire, |v| {
                    matches!(v, START | RUN).then_some(STOP)
                })
                .map_err(|_| INVALID)?;
            poke(j);
            Ok(0)
        }
        52 => {
            while s.state.load(Acquire) != DONE {
                if time::monotonic_ns() >= b {
                    return Err(TIMEOUT);
                }
                park_until(j, b)
            }
            let result = s.result.load(Acquire);
            s.state.store(FREE, Release);
            Ok(result)
        }
        53 if b != 0 && matches!(s.state.load(Acquire), START | RUN) => {
            s.pending.fetch_or(b, AcqRel);
            poke(j);
            Ok(0)
        }
        _ => Err(INVALID),
    }
}
