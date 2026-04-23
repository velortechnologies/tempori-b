//! Bounded async log ring: **no PL011**, **no DAIF games beyond this module**, **no IPC re-entry**.
//! Producers (including `ipc` broker paths under IRQ mask) only push [`LogRecord`]s; the binary
//! crate drains to UART from idle — see `rtos/meetings/rt-2-logging-off-hot-path` (Tabularium).
//! The Emperor’s tithe is measured in masked cycles, not in serial port martyrdom.
//!
//! **IRQ / DAIF invariant:** `try_push` / `pop_into` use a short DAIF mask window only. When invoked
//! from `ipc::critical_section` (already IRQ-masked), `with_irq_masked` nests masks safely: no
//! PL011, no broker re-entry, no `DAIFClr` inside — the Throne forbids re-entrant surprises.

#[cfg(all(target_arch = "aarch64", not(test)))]
use core::arch::asm;
use core::mem::MaybeUninit;

/// Fixed record size for stage-0 forge (fits one timestamped line tail comfortably).
pub const LOG_RECORD_DATA_MAX: usize = 90;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LogRecord {
    task_raw: u16,
    len: u8,
    data: [u8; LOG_RECORD_DATA_MAX],
}

impl LogRecord {
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            task_raw: 0,
            len: 0,
            data: [0; LOG_RECORD_DATA_MAX],
        }
    }

    #[must_use]
    pub fn task_raw(self) -> u16 {
        self.task_raw
    }

    #[must_use]
    pub fn payload(&self) -> &[u8] {
        let n = usize::from(self.len).min(LOG_RECORD_DATA_MAX);
        &self.data[..n]
    }
}

const RING_CAP: usize = 64;

static mut RING: [LogRecord; RING_CAP] = [LogRecord::empty(); RING_CAP];
static mut HEAD: usize = 0;
static mut TAIL: usize = 0;
static mut DROPPED_NEWEST: u64 = 0;

#[inline]
fn ring_full(head: usize, tail: usize) -> bool {
    (tail + 1) % RING_CAP == head
}

#[inline]
fn ring_empty(head: usize, tail: usize) -> bool {
    head == tail
}

#[cfg(all(target_arch = "aarch64", not(test)))]
#[inline]
fn with_irq_masked<R>(f: impl FnOnce() -> R) -> R {
    let saved: u64;
    unsafe {
        asm!("mrs {0}, DAIF", out(reg) saved, options(nomem, nostack));
        asm!("msr DAIFSet, #2", options(nomem, nostack));
    }
    let out = f();
    unsafe {
        asm!("msr DAIF, {0}", in(reg) saved, options(nomem, nostack));
    }
    out
}

#[cfg(any(not(target_arch = "aarch64"), test))]
#[inline]
fn with_irq_masked<R>(f: impl FnOnce() -> R) -> R {
    f()
}

/// **Drop-newest** (compile-time policy): if the ring is full, increment the loss counter and
/// return `false` without blocking.
#[must_use]
pub fn try_push(sender_task_raw: u16, bytes: &[u8]) -> bool {
    let n = bytes.len().min(LOG_RECORD_DATA_MAX);
    let mut rec = LogRecord::empty();
    rec.task_raw = sender_task_raw;
    rec.len = u8::try_from(n).unwrap_or(0);
    rec.data[..n].copy_from_slice(&bytes[..n]);
    with_irq_masked(|| unsafe {
        let head = HEAD;
        let tail = TAIL;
        if ring_full(head, tail) {
            DROPPED_NEWEST = DROPPED_NEWEST.wrapping_add(1);
            return false;
        }
        RING[tail] = rec;
        TAIL = (tail + 1) % RING_CAP;
        true
    })
}

/// Pop one record for UART serialization; returns `false` if the ring was empty.
#[must_use]
pub fn pop_into(out: &mut MaybeUninit<LogRecord>) -> bool {
    with_irq_masked(|| unsafe {
        let head = HEAD;
        let tail = TAIL;
        if ring_empty(head, tail) {
            return false;
        }
        let rec = RING[head];
        HEAD = (head + 1) % RING_CAP;
        out.write(rec);
        true
    })
}

#[must_use]
pub fn dropped_newest_count() -> u64 {
    with_irq_masked(|| unsafe { DROPPED_NEWEST })
}

#[cfg(test)]
fn reset_for_test() {
    with_irq_masked(|| unsafe {
        HEAD = 0;
        TAIL = 0;
        DROPPED_NEWEST = 0;
    });
}

/// Host `cargo test` hygiene — the ring is global `static mut` state.
#[cfg(test)]
pub fn reset_queue_for_tests() {
    reset_for_test();
}

/// Host tests share the global ring; take this guard before any `try_push` / `pop_into` sequence.
#[cfg(test)]
pub(crate) fn lock_ring_for_tests() -> std::sync::MutexGuard<'static, ()> {
    static RING_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    RING_TEST_LOCK
        .lock()
        .expect("async_log ring test lock poisoned")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_pop_roundtrip() {
        let _g = lock_ring_for_tests();
        reset_for_test();
        assert!(try_push(1, b"hello"));
        let mut slot = MaybeUninit::uninit();
        assert!(pop_into(&mut slot));
        let got = unsafe { slot.assume_init() };
        assert_eq!(got.task_raw(), 1);
        assert_eq!(got.payload(), b"hello");
    }

    #[test]
    fn drop_newest_when_full_smoke() {
        let _g = lock_ring_for_tests();
        reset_for_test();
        // Fill ring until one slot remains free (RING_CAP-1 pushes), then one more fills.
        for i in 0..RING_CAP - 1 {
            let b = [b'a' + (i as u8 % 26)];
            assert!(try_push(0, &b), "push {i}");
        }
        // Now full with standard (tail+1)%CAP == head semantics: one slot kept empty as sentinel
        assert!(!try_push(0, b"x"));
        assert_eq!(dropped_newest_count(), 1);
    }
}
