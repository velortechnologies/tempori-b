//! Early DWC2 MMIO probe + EL0-ready lease catalogue smoke on Zero 2 W /
//! QEMU `raspi3ap`.
//!
//! Reads Synopsys core ID + HPRT0, then exercises the same mediated MMIO rules
//! the Driver SDK will use once `primary/dynamic` lands on this board (MMU,
//! SHM, initrd / `user=usb`). See `docs/usb-leases.md` / `docs/zero2w.md`.

use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::PERIPH_BASE;
use crate::bsp::uart;
use crate::mmio;
use crate::usb_dwc2::{self, GSNPSID_OFF, HPRT0_OFF, MMIO_BASE, MMIO_SIZE};

/// BCM283x DWC2 core (same as [`usb_dwc2::MMIO_BASE`]).
const DWC2_BASE: u64 = PERIPH_BASE + 0x98_0000;
/// HPRT0 bit0 — device connected on the root port.
const HPRT0_CONNSTS: u32 = 1;

static DMA_SET: AtomicBool = AtomicBool::new(false);
static DMA_BUS: AtomicU64 = AtomicU64::new(0);
static DMA_CPU: AtomicU64 = AtomicU64::new(0);
static DMA_SIZE: AtomicU64 = AtomicU64::new(0);

/// Read `/soc` `dma-ranges` from the boot DTB. `false` when the DTB has none.
///
/// CPU0 only, once at boot. The DWC2 bind step translates its DMA pool through this window.
pub fn init_dma_range(blob: &[u8]) -> bool {
    let Some(r) = crate::dma_range(blob, b"/soc") else {
        return false;
    };
    DMA_BUS.store(r.bus, Ordering::Relaxed);
    DMA_CPU.store(r.cpu, Ordering::Relaxed);
    DMA_SIZE.store(r.size, Ordering::Relaxed);
    DMA_SET.store(true, Ordering::Release);
    true
}

/// The `/soc` DMA window parsed by [`init_dma_range`], if the DTB had one.
pub fn dma_range() -> Option<crate::DmaRange> {
    DMA_SET.load(Ordering::Acquire).then(|| crate::DmaRange {
        bus: DMA_BUS.load(Ordering::Relaxed),
        cpu: DMA_CPU.load(Ordering::Relaxed),
        size: DMA_SIZE.load(Ordering::Relaxed),
    })
}

/// Print the translated pool bus address.
pub fn log_dma_bus(bus: u64) {
    uart::puts("usb: dma bus=0x");
    put_hex64(bus);
    uart::puts(" (dma-ranges)\n");
}

fn put_hex32(v: u32) {
    for i in (0..8).rev() {
        uart::hex_nibble(((v >> (i * 4)) & 0xf) as u8);
    }
}

fn put_hex64(v: u64) {
    for i in (0..16).rev() {
        uart::hex_nibble(((v >> (i * 4)) & 0xf) as u8);
    }
}

/// Volatile peek of GSNPSID + HPRT0; prints a one-line banner.
///
/// Safe to call after UART `boot_init`. Does not enable the host or reset the
/// port — QEMU may show ConnSts when `usb-storage` is attached on `usb-bus.0`.
pub fn probe_hprt0() {
    debug_assert_eq!(DWC2_BASE, MMIO_BASE);
    let snps = mmio::read32(DWC2_BASE + GSNPSID_OFF);
    let hprt = mmio::read32(DWC2_BASE + HPRT0_OFF);
    uart::puts("usb: dwc2 GSNPSID=0x");
    put_hex32(snps);
    uart::puts(" HPRT0=0x");
    put_hex32(hprt);
    uart::puts("\n");
    if hprt & HPRT0_CONNSTS != 0 {
        uart::puts("usb: dwc2 port connected\n");
    }
    smoke_lease_catalogue(snps);
}

/// Publish the DWC2 window into the lease catalogue shape and re-read GSNPSID
/// through the mediated path (`UsbHost::read` contract).
///
/// This is kernel-only until EL0 `user=usb` can run on raspi3ap (no FDT/initrd,
/// no `primary`/`dynamic` on this board cfg yet).
fn smoke_lease_catalogue(expected_gsnpsid: u32) {
    let w = usb_dwc2::live_dwc2_window();
    let size = w as u32;
    let kind = ((w >> 32) & 0xff) as u8;
    let fixed = w & usb_dwc2::WIN_FLAG_FIXED_PA != 0;
    let live = w & usb_dwc2::WIN_FLAG_MMIO_LIVE != 0;
    if size as u64 != MMIO_SIZE
        || kind != usb_dwc2::WIN_KIND_DWC2
        || !fixed
        || !live
        || !usb_dwc2::mmio_offset_ok(MMIO_SIZE, GSNPSID_OFF)
    {
        uart::puts("usb: lease catalogue BAD\n");
        return;
    }

    uart::puts("usb: lease backend=Dwc2 window=0x");
    put_hex64(MMIO_BASE);
    uart::puts(" size=0x");
    put_hex32(MMIO_SIZE as u32);
    uart::puts(" mmio_live=1\n");

    let snps = match unsafe { usb_dwc2::mediated_read32(MMIO_BASE, MMIO_SIZE, GSNPSID_OFF) } {
        Ok(v) => v,
        Err(_) => {
            uart::puts("usb: lease mediated GSNPSID failed\n");
            return;
        }
    };
    if snps != expected_gsnpsid {
        uart::puts("usb: lease GSNPSID mismatch\n");
        return;
    }
    uart::puts("usb: lease GSNPSID=0x");
    put_hex32(snps);
    uart::puts(" (mediated)\n");
}
