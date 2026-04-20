//! Pi 5 **GIC-400** MMIO (distributor + legacy CPU interface), not GICv3 `ICC_*` sysregs.

use super::{GICC_BASE, GICD_BASE, PPI_ARCH_TIMER};
use crate::mmio;

const GICD_CTLR: u64 = GICD_BASE;
const GICD_IGROUPR0: u64 = GICD_BASE + 0x080;
const GICD_ISENABLER0: u64 = GICD_BASE + 0x100;
const GICD_ICENABLER0: u64 = GICD_BASE + 0x180;
const GICD_IPRIORITYR: u64 = GICD_BASE + 0x400;

const GICC_CTLR: u64 = GICC_BASE;
const GICC_PMR: u64 = GICC_BASE + 0x04;
const GICC_BPR: u64 = GICC_BASE + 0x08;
const GICC_IAR: u64 = GICC_BASE + 0x0C;
const GICC_EOIR: u64 = GICC_BASE + 0x10;

pub fn init() {
    mmio::write32(GICD_CTLR, 0);
    mmio::write32(GICD_ICENABLER0, 0xffff_ffff);
    mmio::write32(GICD_IGROUPR0, 0xffff_ffff);
    for i in 0..8u64 {
        mmio::write32(GICD_IPRIORITYR + i * 4, 0xa0a0_a0a0);
    }
    mmio::write32(GICD_ISENABLER0, 1u32 << PPI_ARCH_TIMER);
    mmio::write32(GICD_CTLR, 3);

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
