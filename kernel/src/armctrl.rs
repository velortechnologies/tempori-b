//! GPU interrupt numbers of the BCM283x ARMCTRL as INTIDs.
//!
//! Host-tested. `hal::rpi_zero2w::gic` does the register access.

/// Synthetic INTID of GPU IRQ 0. GPU IRQ `n` is `GPU_IRQ + n`.
const GPU_IRQ: u32 = 64;
/// DWC2: GPU IRQ 9.
pub const USB_IRQ: u32 = GPU_IRQ + 9;
/// BSC (I2C) controllers: GPU IRQ 53.
pub const I2C_IRQ: u32 = GPU_IRQ + 53;

/// INTID of the lowest line in the two pending banks. The banks show enabled lines only. 1023 means
/// none.
pub fn decode(pending1: u32, pending2: u32) -> u32 {
    let pending = u64::from(pending2) << 32 | u64::from(pending1);
    if pending == 0 {
        return 1023;
    }
    GPU_IRQ + pending.trailing_zeros()
}

/// Bank (0 or 1) and bit of a GPU interrupt. `None` for an INTID that is not a GPU IRQ.
pub fn bank(intid: u32) -> Option<(u64, u32)> {
    let n = intid.checked_sub(GPU_IRQ).filter(|&n| n < 64)?;
    Some((u64::from(n / 32), 1 << (n % 32)))
}

#[test]
fn lowest_pending_line_wins() {
    assert_eq!(decode(1 << 9, 0), USB_IRQ);
    assert_eq!(decode(0, 1 << 21), I2C_IRQ);
    assert_eq!(decode(1 << 9, 1 << 21), USB_IRQ);
    assert_eq!(decode(1 << 31, 0), 64 + 31);
    assert_eq!(decode(0, 1 << 31), 64 + 63);
    assert_eq!(decode(0, 0), 1023);
}

#[test]
fn bank_covers_gpu_lines_only() {
    assert_eq!(bank(USB_IRQ), Some((0, 1 << 9)));
    assert_eq!(bank(I2C_IRQ), Some((1, 1 << 21)));
    assert_eq!(bank(64), Some((0, 1)));
    assert_eq!(bank(127), Some((1, 1 << 31)));
    for id in [0, 1, 30, 63, 128, 1023] {
        assert_eq!(bank(id), None, "intid {id}");
    }
}
