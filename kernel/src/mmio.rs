//! MMIO helpers for BSP drivers (`kernel` lib only).

#[inline]
pub(crate) fn read32(addr: u64) -> u32 {
    // SAFETY: BSP passes only device MMIO addresses valid for the target board.
    unsafe { core::ptr::read_volatile(addr as *const u32) }
}

#[inline]
pub(crate) fn write32(addr: u64, v: u32) {
    // SAFETY: BSP passes only device MMIO addresses valid for the target board.
    unsafe { core::ptr::write_volatile(addr as *mut u32, v) }
}
