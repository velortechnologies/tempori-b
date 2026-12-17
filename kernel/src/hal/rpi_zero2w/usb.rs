//! Early DWC2 MMIO probe on Zero 2 W / QEMU `raspi3ap`.
//!
//! Reads Synopsys core ID + HPRT0 only. No host-channel programming, no EL0
//! lease — those wait on MMU + dynamic Driver SDK for this board (see
//! `docs/usb-leases.md` / `docs/zero2w.md`).

use super::PERIPH_BASE;
use crate::bsp::uart;
use crate::mmio;

/// BCM283x DWC2 core (same as `USB_DWC2_MMIO` in `driver_policy`).
const DWC2_BASE: u64 = PERIPH_BASE + 0x98_0000;
const GSNPSID: u64 = 0x040;
const HPRT0: u64 = 0x440;
/// HPRT0 bit0 — device connected on the root port.
const HPRT0_CONNSTS: u32 = 1;

fn put_hex32(v: u32) {
    for i in (0..8).rev() {
        uart::hex_nibble(((v >> (i * 4)) & 0xf) as u8);
    }
}

/// Volatile peek of GSNPSID + HPRT0; prints a one-line banner.
///
/// Safe to call after UART `boot_init`. Does not enable the host or reset the
/// port — QEMU may show ConnSts when `usb-storage` is attached on `usb-bus.0`.
pub fn probe_hprt0() {
    let snps = mmio::read32(DWC2_BASE + GSNPSID);
    let hprt = mmio::read32(DWC2_BASE + HPRT0);
    uart::puts("usb: dwc2 GSNPSID=0x");
    put_hex32(snps);
    uart::puts(" HPRT0=0x");
    put_hex32(hprt);
    uart::puts("\n");
    if hprt & HPRT0_CONNSTS != 0 {
        uart::puts("usb: dwc2 port connected\n");
    }
}
