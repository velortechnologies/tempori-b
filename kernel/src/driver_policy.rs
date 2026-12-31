//! QEMU virt v1: closed device catalogue, no caller-selected physical addresses.
pub const UART: u64 = 1;
pub const FW: u64 = 2;
pub const PAGE: usize = 4096;
pub fn grant(
    issuer: usize,
    child: u64,
    held: bool,
    device: u64,
    occupied: bool,
) -> Result<(), u64> {
    if issuer != 0 || child == 0 || !held {
        return Err(8);
    }
    if !matches!(device, UART | FW | VIRTIO | USB) {
        return Err(3);
    }
    if occupied {
        return Err(2);
    }
    Ok(())
}
pub fn span(pages: u64, offset: u64, len: u64) -> Result<usize, u64> {
    if !(1..=64).contains(&pages)
        || !(1..=4).contains(&len)
        || offset
            .checked_add(len)
            .is_none_or(|end| end > pages * PAGE as u64)
    {
        return Err(3);
    }
    Ok(offset as usize)
}
/// 2 MiB stage-1 block that holds ECAM bus 0 (1 MiB). `Err(3)` unless `ecam_base` is 1 MiB aligned.
pub fn ecam_bus0_block(ecam_base: u64) -> Result<u64, u64> {
    if ecam_base % (1 << 20) != 0 {
        return Err(3);
    }
    Ok(ecam_base & !((2 << 20) - 1))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounds() {
        for (n, o, l) in [
            (0, 0, 1),
            (65, 0, 4),
            (1, u64::MAX, 2),
            (1, 4093, 4),
            (1, 0, 0),
            (1, 0, 5),
        ] {
            assert_eq!(span(n, o, l), Err(3))
        }
        assert_eq!(span(2, 4094, 4), Ok(4094));
        assert_eq!(span(64, 64 * 4096 - 4, 4), Ok(64 * 4096 - 4));
    }
    #[test]
    fn ecam_bus0_block_alignment() {
        assert_eq!(ecam_bus0_block(0x40_1000_0000), Ok(0x40_1000_0000));
        assert_eq!(ecam_bus0_block(0x3f00_0000), Ok(0x3f00_0000));
        assert_eq!(ecam_bus0_block(0x3f10_0000), Ok(0x3f00_0000));
        assert_eq!(ecam_bus0_block(0x3f00_1000), Err(3));
    }
    #[test]
    fn closed_catalogue() {
        assert_eq!(grant(1, 17, true, UART, false), Err(8));
        assert_eq!(grant(0, 0, true, UART, false), Err(8));
        assert_eq!(grant(0, 17, false, FW, false), Err(8));
        assert_eq!(grant(0, 17, true, 0x9040000, false), Err(3));
        assert_eq!(grant(0, 17, true, FW, true), Err(2));
        assert_eq!(grant(0, 17, true, UART, false), Ok(()))
    }
}

/// Fixed DMA slots in the coherent packet arena, beyond the IPC control page.
pub const VIRTIO: u64 = 3;
pub const DEPTH: usize = 8;
pub const STRIDE: usize = 2048;
pub fn dma_slot(q: u64, id: u64, len: u64) -> Result<usize, u64> {
    if q > 1 || id >= DEPTH as u64 || !(1..=STRIDE as u64).contains(&len) {
        return Err(3);
    }
    Ok(PAGE + (q as usize * DEPTH + id as usize) * STRIDE)
}
#[test]
fn dma_bounds() {
    for (q, id, n) in [
        (0, 8, 1),
        (2, 0, 1),
        (1, u64::MAX, 1),
        (0, 0, 0),
        (0, 1, 2049),
        (1, 1, u64::MAX),
    ] {
        assert_eq!(dma_slot(q, id, n), Err(3))
    }
    assert_eq!(dma_slot(1, 7, 2048).unwrap() + 2048, 9 * PAGE);
}

/// Host-controller lease (xHCI PCI stand-in or DWC2 fixed MMIO). One exclusive
/// Usb0 owner; DMA arena is a private SHM pool, never an EL0-supplied PA.
pub const USB: u64 = 4;
/// Pages pinned for command/event/transfer rings and device contexts.
pub const USB_POOL_PAGES: usize = 16;
/// qemu-xhci on `virt` — BAR0 via minimal PCI ECAM walk (ECAM window from the DTB).
pub const USB_BACKEND_XHCI_PCI: u64 = 1;
/// Synopsys DWC2 fixed window (Zero 2 W / raspi3ap). Shared with [`crate::usb_dwc2`].
pub const USB_BACKEND_DWC2: u64 = crate::usb_dwc2::BACKEND_DWC2;
/// Composite xHCI BAR0 (CAP + OP + runtime + doorbell live at offsets).
pub const USB_WIN_BAR0: u64 = 0;
/// DWC2 core register window.
pub const USB_WIN_DWC2: u64 = 0;
/// BCM283x DWC2 host MMIO (raspi3 / Zero 2 W). Documented for the DWC2 path.
pub const USB_DWC2_MMIO: u64 = crate::usb_dwc2::MMIO_BASE;
pub const USB_DWC2_SIZE: u64 = crate::usb_dwc2::MMIO_SIZE;
/// Window info bit40: fixed PA (DWC2). Bit41: mediated MMIO is live.
pub const USB_WIN_FLAG_FIXED_PA: u64 = crate::usb_dwc2::WIN_FLAG_FIXED_PA;
pub const USB_WIN_FLAG_MMIO_LIVE: u64 = crate::usb_dwc2::WIN_FLAG_MMIO_LIVE;

/// Pack `window(i)` return: size, kind, optional live/fixed flags.
pub fn usb_window_info(size: u32, kind: u8, fixed_pa: bool, mmio_live: bool) -> u64 {
    crate::usb_dwc2::window_info(size, kind, fixed_pa, mmio_live)
}

/// Size a 64-bit PCI memory BAR from all-ones probe masks (attribute bits cleared).
pub fn pci_bar64_size(lo_mask: u32, hi_mask: u32) -> u64 {
    let mut m = ((hi_mask as u64) << 32) | (lo_mask as u64);
    m &= !0xf;
    if m == 0 {
        return 0;
    }
    (!m).wrapping_add(1)
}

/// Device whose owner may wait for interrupt `line` through `WAIT_ANY` or a bpoll descriptor.
///
/// The Pi 4 header lines 3 to 5 have their own owner table.
pub fn line_device(line: u64) -> Option<u64> {
    match line {
        1 => Some(VIRTIO),
        2 => Some(UART),
        6 => Some(USB),
        _ => None,
    }
}

/// Accepts an IRQ ack only for the event the owner last received. `Err(3)` otherwise.
pub fn usb_ack(pending: u64, event: u64) -> Result<(), u64> {
    if event == 0 || pending != event {
        return Err(3);
    }
    Ok(())
}

/// Synthetic INTID the Zero 2 W shim reports for GPU IRQ 9 (DWC2): 64 + 9.
pub const ZERO_USB_IRQ: u32 = 73;
/// BCM2836 core IRQ source bit for the GPU interrupt line.
const ZERO_SRC_GPU: u32 = 1 << 8;
/// ARMCTRL pending-1 bit for GPU IRQ 9.
const ZERO_PENDING1_USB: u32 = 1 << 9;

/// Decodes the BCM2836 core source and ARMCTRL pending-1 into an INTID. 1023 means none.
pub fn zero_decode_irq(core_src: u32, pending1: u32) -> u32 {
    if core_src & ZERO_SRC_GPU != 0 && pending1 & ZERO_PENDING1_USB != 0 {
        ZERO_USB_IRQ
    } else {
        1023
    }
}

/// Pages mapped into EL0 for a controller register window (4 KiB..=256 KiB, page multiple).
pub fn usb_window_pages(size: u64) -> Result<usize, u64> {
    let page = PAGE as u64;
    if size == 0 || size % page != 0 || size > 64 * page {
        return Err(3);
    }
    Ok((size / page) as usize)
}

/// Offset into the USB DMA pool must be page-aligned and in-range.
pub fn usb_bus_offset(pages: u64, offset: u64, len: u64) -> Result<usize, u64> {
    if pages != USB_POOL_PAGES as u64
        || len == 0
        || offset % PAGE as u64 != 0
        || offset
            .checked_add(len)
            .is_none_or(|end| end > pages * PAGE as u64)
    {
        return Err(3);
    }
    Ok(offset as usize)
}

#[test]
fn usb_ack_matches_pending_only() {
    assert_eq!(usb_ack(3, 3), Ok(()));
    assert_eq!(usb_ack(3, 2), Err(3));
    assert_eq!(usb_ack(0, 0), Err(3));
}

#[test]
fn zero_gpu_usb_irq_decode() {
    assert_eq!(zero_decode_irq(1 << 8, 1 << 9), ZERO_USB_IRQ);
    assert_eq!(zero_decode_irq(1 << 8, 0), 1023);
    assert_eq!(zero_decode_irq(0, 1 << 9), 1023);
}

#[test]
fn usb_window_pages_bounds() {
    assert_eq!(usb_window_pages(0x4000), Ok(4));
    assert_eq!(usb_window_pages(0x1_0000), Ok(16));
    assert_eq!(usb_window_pages(0), Err(3));
    assert_eq!(usb_window_pages(0x1800), Err(3));
    assert_eq!(usb_window_pages(65 * 4096), Err(3));
}

#[test]
fn usb_catalogue() {
    assert_eq!(grant(0, 17, true, USB, false), Ok(()));
    assert_eq!(grant(0, 17, true, 5, false), Err(3));
    assert_eq!(usb_bus_offset(USB_POOL_PAGES as u64, 0, 4096), Ok(0));
    assert_eq!(usb_bus_offset(USB_POOL_PAGES as u64, 4096, 4096), Ok(4096));
    assert_eq!(usb_bus_offset(USB_POOL_PAGES as u64, 1, 4096), Err(3));
    assert_eq!(
        usb_bus_offset(USB_POOL_PAGES as u64, (USB_POOL_PAGES as u64) * 4096, 1),
        Err(3)
    );
    assert_eq!(usb_bus_offset(8, 0, 4096), Err(3));
    assert_eq!(
        usb_window_info(0x4000, 1, false, true),
        0x4000 | (1 << 32) | USB_WIN_FLAG_MMIO_LIVE
    );
    // qemu-xhci BAR0 is typically 16 KiB.
    assert_eq!(pci_bar64_size(0xffff_c004, 0xffff_ffff), 0x4000);
}

#[test]
fn irq_lines_name_their_device() {
    assert_eq!(line_device(1), Some(VIRTIO));
    assert_eq!(line_device(2), Some(UART));
    assert_eq!(line_device(6), Some(USB));
    for line in [0, 3, 4, 5, 7, u64::MAX] {
        assert_eq!(line_device(line), None, "line {line}");
    }
}
