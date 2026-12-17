//! Minimal PCI ECAM walk for QEMU `virt` + `qemu-xhci` (Red Hat 1b36:000d).
//!
//! The ECAM window, the 32-bit MMIO window and the INTx map come from the DTB
//! `pci-host-ecam-generic` node ([`init_from_dtb`]). Both ECAM placements of `virt` work.
//! BAR0 is programmed at the start of the DTB 32-bit MMIO window.
//! MSI / ITS routing is out of scope. INTx reaches the GIC as a level SPI (`intx_intid`).

use core::arch::asm;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed, Ordering::Release};

use super::mmu::map_device_block_2m;
use super::uart;
use crate::driver_policy::ecam_bus0_block;
use crate::{IntxMap, PciHost};

static ECAM_BASE: AtomicU64 = AtomicU64::new(0);
static MMIO_CPU: AtomicU64 = AtomicU64::new(0);
static MMIO_SIZE: AtomicU64 = AtomicU64::new(0);
static INTX_MASK_HI: AtomicU64 = AtomicU64::new(0);
static INTX_MASK_PIN: AtomicU64 = AtomicU64::new(0);
static INTX_LEN: AtomicU64 = AtomicU64::new(0);
/// Packed `unit_hi << 32 | pin << 16 | intid` per interrupt-map row.
static INTX_ROWS: [AtomicU64; IntxMap::MAX] = [const { AtomicU64::new(0) }; IntxMap::MAX];

fn put_hex16(v: u64) {
    uart::puts("0x");
    for shift in (0..16).rev() {
        uart::hex_nibble(((v >> (shift * 4)) & 0xf) as u8);
    }
}

/// Read the PCIe host from the DTB, map bus-0 ECAM and the MMIO window, store the INTx map.
///
/// # Safety
/// CPU0 only, once, after `ram::init` and before any address-space root is cloned.
pub unsafe fn init_from_dtb(blob: &[u8]) -> bool {
    let Some(h): Option<PciHost> = crate::pci_host(blob) else {
        uart::puts("pci: no pci-host-ecam-generic node in DTB\n");
        return false;
    };
    let mapped = ecam_bus0_block(h.ecam_base)
        .ok()
        .zip(Some(h.mmio32_cpu & !((2 << 20) - 1)))
        .is_some_and(|(ecam, mmio)| unsafe {
            map_device_block_2m(ecam).is_ok() && map_device_block_2m(mmio).is_ok()
        });
    if !mapped {
        uart::puts("pci: cannot map ECAM or MMIO window\n");
        return false;
    }
    if let Some(map) = crate::pci_intx_map(blob) {
        INTX_MASK_HI.store(u64::from(map.mask_hi), Relaxed);
        INTX_MASK_PIN.store(u64::from(map.mask_pin), Relaxed);
        for (slot, r) in INTX_ROWS.iter().zip(&map.rows[..map.len]) {
            slot.store(
                u64::from(r.unit_hi) << 32 | u64::from(r.pin) << 16 | u64::from(r.intid),
                Relaxed,
            );
        }
        INTX_LEN.store(map.len as u64, Relaxed);
    }
    MMIO_CPU.store(h.mmio32_cpu, Relaxed);
    MMIO_SIZE.store(h.mmio32_size, Relaxed);
    ECAM_BASE.store(h.ecam_base, Release);
    uart::puts("pci: ecam=");
    put_hex16(h.ecam_base);
    uart::puts(" mmio32=");
    put_hex16(h.mmio32_cpu);
    uart::puts(" (dtb)\n");
    true
}

/// GIC INTID for INTx `pin` (1..=4) of `devfn`, from the parsed DTB `interrupt-map`.
pub fn intx_intid(devfn: u8, pin: u8) -> Option<u32> {
    let len = INTX_LEN.load(Relaxed) as usize;
    let mut map = IntxMap {
        mask_hi: INTX_MASK_HI.load(Relaxed) as u32,
        mask_pin: INTX_MASK_PIN.load(Relaxed) as u32,
        len,
        ..IntxMap::default()
    };
    for (row, slot) in map.rows.iter_mut().zip(&INTX_ROWS).take(len) {
        let v = slot.load(Relaxed);
        *row = crate::fdt::IntxEntry {
            unit_hi: (v >> 32) as u32,
            pin: (v >> 16) as u16 as u32,
            intid: v as u16 as u32,
        };
    }
    map.lookup(devfn, pin)
}

/// Red Hat / QEMU xHCI (`qemu-xhci`).
pub const XHCI_VENDOR: u16 = 0x1b36;
pub const XHCI_DEVICE: u16 = 0x000d;

const CFG_VENDOR: u16 = 0x00;
const CFG_COMMAND: u16 = 0x04;
const CFG_BAR0: u16 = 0x10;
const CFG_BAR1: u16 = 0x14;
/// Dword with Interrupt Line (byte 0) and Interrupt Pin (byte 1).
const CFG_INTERRUPT: u16 = 0x3c;
const CMD_MEM: u16 = 1 << 1;
const CMD_BUS_MASTER: u16 = 1 << 2;

/// Programmed BAR0 for qemu-xhci after a successful [`probe_xhci_bar0`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct XhciBar0 {
    pub base: u64,
    pub size: u64,
    /// Config-space device/function (`dev << 3 | fn`) on bus 0.
    pub devfn: u8,
    /// Interrupt Pin register (1 = INTA .. 4 = INTD).
    pub pin: u8,
}

#[inline]
fn ecam_addr(bus: u8, dev: u8, func: u8, offset: u16) -> usize {
    debug_assert!(dev < 32 && func < 8 && offset < 4096);
    (ECAM_BASE.load(Relaxed)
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

/// Scan bus 0 for qemu-xhci, size BAR0, place it at the DTB MMIO window start, enable MEM+BM.
///
/// # Safety
/// [`init_from_dtb`] must have returned `true` (it maps the ECAM and MMIO blocks).
pub unsafe fn probe_xhci_bar0() -> Option<XhciBar0> {
    if ECAM_BASE.load(Relaxed) == 0 {
        return None;
    }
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
    let base = MMIO_CPU.load(Relaxed);
    if size == 0 || size > 0x10_0000 || size > MMIO_SIZE.load(Relaxed) || (base & (size - 1)) != 0 {
        return None;
    }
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
    let pin = (unsafe { cfg_read32(bus, dev, func, CFG_INTERRUPT) } >> 8) as u8;
    Some(XhciBar0 {
        base,
        size,
        devfn: dev << 3 | func,
        pin,
    })
}
