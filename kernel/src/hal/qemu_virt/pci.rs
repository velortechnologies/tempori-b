//! Minimal PCI ECAM walk for QEMU `virt` + `qemu-xhci` (Red Hat 1b36:000d).
//!
//! Requires machine property `highmem-ecam=off` so ECAM sits at [`ECAM_BASE`]
//! (default virt places ECAM at 0x4010_0000_0000, outside the stage-1A map).
//! BAR0 is programmed into the low PCI MMIO window at [`PCI_MMIO_BASE`].
//! MSI / ITS routing is out of scope — CAPLENGTH-class MMIO only.

use core::arch::asm;

use super::{PCI_ECAM_BASE as ECAM_BASE, PCI_MMIO_BASE};

/// Red Hat / QEMU xHCI (`qemu-xhci`).
pub const XHCI_VENDOR: u16 = 0x1b36;
pub const XHCI_DEVICE: u16 = 0x000d;

const CFG_VENDOR: u16 = 0x00;
const CFG_COMMAND: u16 = 0x04;
const CFG_BAR0: u16 = 0x10;
const CFG_BAR1: u16 = 0x14;
const CMD_MEM: u16 = 1 << 1;
const CMD_BUS_MASTER: u16 = 1 << 2;

/// Programmed BAR0 for qemu-xhci after a successful [`probe_xhci_bar0`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct XhciBar0 {
    pub base: u64,
    pub size: u64,
}

#[inline]
fn ecam_addr(bus: u8, dev: u8, func: u8, offset: u16) -> usize {
    debug_assert!(dev < 32 && func < 8 && offset < 4096);
    (ECAM_BASE
        + ((bus as u64) << 20)
        + ((dev as u64) << 15)
        + ((func as u64) << 12)
        + (offset as u64 & !3)) as usize
}

#[inline]
unsafe fn cfg_read32(bus: u8, dev: u8, func: u8, offset: u16) -> u32 {
    let p = ecam_addr(bus, dev, func, offset) as *const u32;
    unsafe {
        let v = p.read_volatile();
        asm!("dmb oshld", options(nostack));
        v
    }
}

#[inline]
unsafe fn cfg_write32(bus: u8, dev: u8, func: u8, offset: u16, val: u32) {
    let p = ecam_addr(bus, dev, func, offset) as *mut u32;
    unsafe {
        asm!("dmb oshst", options(nostack));
        p.write_volatile(val);
        asm!("dsb sy", options(nostack));
    }
}

/// True if BAR0 low dword encodes a 64-bit memory BAR (type bits 2:1 == 10b).
pub fn is_mem_bar64(bar0_lo: u32) -> bool {
    bar0_lo & 1 == 0 && (bar0_lo >> 1) & 0b11 == 0b10
}

/// Size a 64-bit memory BAR from all-ones probe masks (keep in sync with
/// `driver_policy::pci_bar64_size` host tests).
fn bar64_size(lo_mask: u32, hi_mask: u32) -> u64 {
    let mut m = ((hi_mask as u64) << 32) | (lo_mask as u64);
    m &= !0xf;
    if m == 0 {
        return 0;
    }
    (!m).wrapping_add(1)
}

/// Scan bus 0 for qemu-xhci, size BAR0, place it at [`PCI_MMIO_BASE`], enable MEM+BM.
///
/// # Safety
/// Identity map must already cover [`ECAM_BASE`] and [`PCI_MMIO_BASE`]. Call only
/// when the guest machine uses low ECAM (`highmem-ecam=off`).
pub unsafe fn probe_xhci_bar0() -> Option<XhciBar0> {
    for dev in 0u8..32 {
        for func in 0u8..8 {
            let id = unsafe { cfg_read32(0, dev, func, CFG_VENDOR) };
            if id == 0xffff_ffff {
                if func == 0 {
                    break;
                }
                continue;
            }
            let vendor = id as u16;
            let device = (id >> 16) as u16;
            if vendor != XHCI_VENDOR || device != XHCI_DEVICE {
                continue;
            }
            return unsafe { program_bar0(0, dev, func) };
        }
    }
    None
}

unsafe fn program_bar0(bus: u8, dev: u8, func: u8) -> Option<XhciBar0> {
    let bar0 = unsafe { cfg_read32(bus, dev, func, CFG_BAR0) };
    if !is_mem_bar64(bar0) {
        return None;
    }
    unsafe {
        cfg_write32(bus, dev, func, CFG_BAR0, 0xffff_ffff);
        cfg_write32(bus, dev, func, CFG_BAR1, 0xffff_ffff);
    }
    let lo_mask = unsafe { cfg_read32(bus, dev, func, CFG_BAR0) };
    let hi_mask = unsafe { cfg_read32(bus, dev, func, CFG_BAR1) };
    let size = bar64_size(lo_mask, hi_mask);
    if size == 0 || size > 0x10_0000 || (PCI_MMIO_BASE & (size - 1)) != 0 {
        return None;
    }
    let base = PCI_MMIO_BASE;
    unsafe {
        cfg_write32(bus, dev, func, CFG_BAR0, base as u32);
        cfg_write32(bus, dev, func, CFG_BAR1, (base >> 32) as u32);
        let cmd = cfg_read32(bus, dev, func, CFG_COMMAND) as u16;
        cfg_write32(
            bus,
            dev,
            func,
            CFG_COMMAND,
            (cmd | CMD_MEM | CMD_BUS_MASTER) as u32,
        );
    }
    Some(XhciBar0 { base, size })
}
