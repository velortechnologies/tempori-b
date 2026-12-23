//! Shared Pi 5 and ODROID-N2 **GIC-400** MMIO (distributor + legacy CPU interface), not GICv3 `ICC_*` sysregs.

use core::arch::asm;

use super::uart;
use super::{GICC_BASE, GICD_BASE, PPI_ARCH_TIMER};
use crate::mmio;

const GICD_CTLR: u64 = GICD_BASE;
const GICD_IGROUPR0: u64 = GICD_BASE + 0x080;
const GICD_ISENABLER0: u64 = GICD_BASE + 0x100;
const GICD_ICENABLER0: u64 = GICD_BASE + 0x180;
const GICD_IPRIORITYR: u64 = GICD_BASE + 0x400;
const GICD_ICFGR1: u64 = GICD_BASE + 0xC04;
const GICD_TYPER: u64 = GICD_BASE + 0x004;
const GICD_IIDR: u64 = GICD_BASE + 0x008;
const GICD_ISPENDR0: u64 = GICD_BASE + 0x200;
#[cfg(board = "rpi4")]
const GICD_ICPENDR0: u64 = GICD_BASE + 0x280;
#[cfg(board = "rpi4")]
const GICD_ITARGETSR: u64 = GICD_BASE + 0x800;

const GICC_CTLR: u64 = GICC_BASE;
const GICC_PMR: u64 = GICC_BASE + 0x04;
const GICC_BPR: u64 = GICC_BASE + 0x08;
const GICC_IAR: u64 = GICC_BASE + 0x0C;
const GICC_EOIR: u64 = GICC_BASE + 0x10;
const GICC_IIDR: u64 = GICC_BASE + 0xfc;

fn put_u32_hex(v: u32) {
    uart::puts("0x");
    for s in (0..8).rev() {
        uart::hex_nibble(((v >> (s * 4)) & 0xf) as u8);
    }
}

/// One-shot serial snapshot after [`init`] (Logis: register confession if IRQs stay silent).
pub fn report_bringup_snapshot() {
    let typer = mmio::read32(GICD_TYPER);
    let dist_iidr = mmio::read32(GICD_IIDR);
    let isen0 = mmio::read32(GICD_ISENABLER0);
    let ispend0 = mmio::read32(GICD_ISPENDR0);
    let cpu_iidr = mmio::read32(GICC_IIDR);
    let ctlr = mmio::read32(GICC_CTLR);
    let pmr = mmio::read32(GICC_PMR);
    let cntp_ctl: u64;
    unsafe {
        asm!("mrs {0}, CNTP_CTL_EL0", out(reg) cntp_ctl, options(nomem, nostack));
    }

    uart::puts("temporis stage0: gic: GICD_TYPER=");
    put_u32_hex(typer);
    uart::puts(" GICD_IIDR=");
    put_u32_hex(dist_iidr);
    uart::puts(" ISENABLER0=");
    put_u32_hex(isen0);
    uart::puts(" ISPENDR0=");
    put_u32_hex(ispend0);
    uart::puts("\ntemporis stage0: gic: GICC_IIDR=");
    put_u32_hex(cpu_iidr);
    uart::puts(" GICC_CTLR=");
    put_u32_hex(ctlr);
    uart::puts(" GICC_PMR=");
    put_u32_hex(pmr);
    uart::puts(" CNTP_CTL_EL0=0x");
    for s in (0..16).rev() {
        uart::hex_nibble(((cntp_ctl >> (s * 4)) & 0xf) as u8);
    }
    uart::puts("\n");
}

pub fn init() {
    mmio::write32(GICD_CTLR, 0);
    init_local();
    mmio::write32(GICD_CTLR, 3);
}
pub fn init_local() {
    mmio::write32(GICD_ICENABLER0, 0xffff_ffff);
    mmio::write32(GICD_IGROUPR0, 0xffff_ffff);
    for i in 0..8u64 {
        mmio::write32(GICD_IPRIORITYR + i * 4, 0xa0a0_a0a0);
    }
    /* PPI 16–31: two bits per INTID — 0 = level-sensitive (arch timer PPI); reset may be edge. */
    mmio::write32(GICD_ICFGR1, 0);
    mmio::write32(GICD_ISENABLER0, 1u32 << PPI_ARCH_TIMER);

    mmio::write32(GICC_PMR, 0xff);
    mmio::write32(GICC_BPR, 0);
    mmio::write32(GICC_CTLR, 3);
}

#[inline]
pub fn iar1() -> u32 {
    mmio::read32(GICC_IAR)
}

#[inline]
pub fn eoir1(id: u32) {
    mmio::write32(GICC_EOIR, id);
}

#[inline]
pub fn dir(_id: u32) {}

#[cfg(board = "rpi4")]
pub const MAIL_SGI: u32 = 1;
#[cfg(board = "rpi4")]
pub fn enable_mail() {
    mmio::write32(GICD_ISENABLER0, 1 << MAIL_SGI);
}
#[cfg(board = "rpi4")]
pub fn send_mail(cpu: usize) {
    assert!(cpu < 4);
    unsafe { asm!("dsb ishst", options(nostack)) };
    mmio::write32(GICD_BASE + 0xf00, (1u32 << (16 + cpu)) | MAIL_SGI);
}

/// Shared peripheral interrupt lines.
#[cfg(board = "rpi4")]
pub mod spi {
    use super::*;

    fn write(base: u64, intid: u32) {
        mmio::write32(base + 4 * u64::from(intid / 32), 1 << (intid % 32));
        unsafe { asm!("dsb sy", options(nostack)) }
    }

    /// Masks the line.
    pub fn mask(intid: u32) {
        write(GICD_ICENABLER0, intid)
    }

    /// Unmasks the line.
    pub fn unmask(intid: u32) {
        write(GICD_ISENABLER0, intid)
    }

    /// Routes the masked line to `cpu` at priority `0xa0` and drops a latched state.
    pub fn route(intid: u32, cpu: usize) {
        assert!((32..1020).contains(&intid) && cpu < 4);
        unsafe {
            ((GICD_ITARGETSR + u64::from(intid)) as *mut u8).write_volatile(1 << cpu);
            ((GICD_IPRIORITYR + u64::from(intid)) as *mut u8).write_volatile(0xa0);
            asm!("dsb sy", options(nostack));
        }
        write(GICD_ICPENDR0, intid)
    }
}
