//! DWC2 USB host lease catalogue (EL0-ready contract).
//!
//! Shared by the Zero HAL kernel smoke and (later) `primary/dynamic/usb.rs`
//! when `RTOS_BOARD=rpi-zero2w` gains MMU + Driver SDK. See `docs/usb-leases.md`.

/// Synopsys DWC2 backend id (`UsbHost::bind` → `UsbBackend::Dwc2`).
pub const BACKEND_DWC2: u64 = 2;
/// BCM283x DWC2 core MMIO (Zero 2 W / QEMU `raspi3ap`).
pub const MMIO_BASE: u64 = 0x3f98_0000;
/// Fixed core window size (64 KiB).
pub const MMIO_SIZE: u64 = 0x1_0000;
/// Catalogue window kind: DWC2 core registers.
pub const WIN_KIND_DWC2: u8 = 2;
/// Window info bit40: fixed PA (DWC2).
pub const WIN_FLAG_FIXED_PA: u64 = 1 << 40;
/// Window info bit41: mediated MMIO is live.
pub const WIN_FLAG_MMIO_LIVE: u64 = 1 << 41;
/// GSNPSID register offset inside the DWC2 core window.
pub const GSNPSID_OFF: u64 = 0x040;
/// HPRT0 register offset.
pub const HPRT0_OFF: u64 = 0x440;

/// Pack `window(i)` return: size, kind, optional live/fixed flags.
pub fn window_info(size: u32, kind: u8, fixed_pa: bool, mmio_live: bool) -> u64 {
    let mut w = size as u64 | ((kind as u64) << 32);
    if fixed_pa {
        w |= WIN_FLAG_FIXED_PA;
    }
    if mmio_live {
        w |= WIN_FLAG_MMIO_LIVE;
    }
    w
}

/// Closed DWC2 catalogue entry once bind would succeed on this board.
pub fn live_dwc2_window() -> u64 {
    window_info(MMIO_SIZE as u32, WIN_KIND_DWC2, true, true)
}

/// Validate a 4-byte aligned mediated MMIO access into a programmed window.
pub fn mmio_offset_ok(size: u64, off: u64) -> bool {
    off % 4 == 0 && off.checked_add(4).is_some_and(|end| end <= size)
}

/// Mediated 32-bit read at `base + off` (same rules as Driver SDK op 135).
///
/// # Safety
/// `base` must be a live MMIO window the caller is allowed to touch.
pub unsafe fn mediated_read32(base: u64, size: u64, off: u64) -> Result<u32, u64> {
    if base == 0 || size == 0 || !mmio_offset_ok(size, off) {
        return Err(3);
    }
    let addr = (base + off) as usize;
    let v = unsafe { (addr as *const u32).read_volatile() };
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dwc2_catalogue_live() {
        let w = live_dwc2_window();
        assert_eq!(w as u32, MMIO_SIZE as u32);
        assert_eq!(((w >> 32) & 0xff) as u8, WIN_KIND_DWC2);
        assert_ne!(w & WIN_FLAG_FIXED_PA, 0);
        assert_ne!(w & WIN_FLAG_MMIO_LIVE, 0);
        assert!(mmio_offset_ok(MMIO_SIZE, GSNPSID_OFF));
        assert!(mmio_offset_ok(MMIO_SIZE, HPRT0_OFF));
        assert!(!mmio_offset_ok(MMIO_SIZE, 1));
        assert!(!mmio_offset_ok(MMIO_SIZE, MMIO_SIZE));
    }
}
