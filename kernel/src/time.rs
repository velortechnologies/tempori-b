//! Monotonic time from the ARM generic timer counter (`CNTPCT_EL0` / `CNTFRQ_EL0`).
//! Scheduling may use separate tick accounting; this clock stays hardware-backed per meeting notes.

use core::arch::asm;

/// Raw physical counter value (wraps).
#[inline]
pub fn counter() -> u64 {
    let v: u64;
    unsafe {
        asm!("mrs {0}, CNTPCT_EL0", out(reg) v, options(nomem, nostack));
    }
    v
}

/// Counter frequency in Hz (QEMU `virt` typically matches host).
#[inline]
pub fn freq() -> u64 {
    let v: u64;
    unsafe {
        asm!("mrs {0}, CNTFRQ_EL0", out(reg) v, options(nomem, nostack));
    }
    v
}

/// Nanoseconds since boot from the generic timer (best effort; `u64` wraps on long runtimes).
#[inline]
pub fn monotonic_ns() -> u64 {
    let f = freq();
    if f == 0 {
        return 0;
    }
    let c = counter();
    // (c * 1_000_000_000) / f — do 128-bit mul to avoid overflow for large c.
    let hi = u128::from(c >> 32) * 1_000_000_000u128;
    let lo = u128::from(c & 0xffff_ffff) * 1_000_000_000u128;
    let num = hi + lo;
    #[allow(clippy::cast_possible_truncation)]
    let ns = (num / u128::from(f)) as u64;
    ns
}
