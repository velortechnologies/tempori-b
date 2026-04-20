//! GICv3 distributor + redistributors on QEMU `virt`.

use core::arch::asm;

use super::{GICD_BASE, GICR_BASE, GICR_SGI_OFFSET, PPI_ARCH_TIMER};
use crate::mmio;

fn sgi_frame(cpu: u64) -> u64 {
    GICR_BASE + cpu * 0x2_0000 + GICR_SGI_OFFSET
}

pub fn init() {
    /*
     * Distributor: ARE_NS + EnableGrp1NS — timer PPI is non-secure Group 1.
     * (Bit 1 is EnableGrp1S; bit 2 is EnableGrp1NS — see ARM IHI0069 GICD_CTLR.)
     */
    mmio::write32(GICD_BASE, (1 << 5) | (1 << 2) | (1 << 0));
    while mmio::read32(GICD_BASE) & (1 << 31) != 0 {
        core::hint::spin_loop();
    }

    let sgi = sgi_frame(0);
    /* Mark SGIs/PPIs as Group 1 (NS). */
    mmio::write32(sgi + 0x080, u32::MAX);

    /* GICR IPRIORITYR words @ +0x400: four 8-bit priorities per aligned u32 (ARM IHI0069). */
    let slot = u64::from(PPI_ARCH_TIMER);
    let pri_reg = sgi + 0x400 + (slot / 4) * 4;
    let shift = u32::try_from((slot % 4) * 8).unwrap_or(0);
    let mut w = mmio::read32(pri_reg);
    w &= !(0xff << shift);
    /* Low numeric priority = high urgency; 0x10 leaves headroom below PMR 0xff. */
    w |= 0x10 << shift;
    mmio::write32(pri_reg, w);

    mmio::write32(sgi + 0x100, 1u32 << PPI_ARCH_TIMER);
    /* PPI 16–31: two bits per INTID — 0 = level-sensitive (arch timer); reset may be edge. */
    mmio::write32(sgi + 0xC04, 0);

    unsafe {
        let mut ctlr: u64;
        asm!("mrs {0}, ICC_CTLR_EL1", out(reg) ctlr, options(nomem, nostack));
        ctlr |= 1 << 1;
        asm!("msr ICC_CTLR_EL1, {0}", in(reg) ctlr, options(nomem, nostack));

        asm!("msr ICC_SRE_EL1, {0}", in(reg) 7u64, options(nomem, nostack));
        asm!("msr ICC_PMR_EL1, {0}", in(reg) 0xffu64, options(nomem, nostack));
        asm!("msr ICC_BPR1_EL1, {0}", in(reg) 0u64, options(nomem, nostack));
        asm!("msr ICC_IGRPEN1_EL1, {0}", in(reg) 1u64, options(nomem, nostack));
        asm!("msr ICC_IGRPEN0_EL1, {0}", in(reg) 1u64, options(nomem, nostack));
        asm!("isb", options(nomem, nostack));
    }
}

#[inline]
pub fn iar1() -> u32 {
    let v: u64;
    unsafe {
        asm!("mrs {0}, ICC_IAR1_EL1", out(reg) v, options(nomem, nostack));
    }
    (v & 0xFFFF_FFFF) as u32
}

#[inline]
pub fn eoir1(id: u32) {
    let id64 = u64::from(id);
    unsafe {
        asm!("msr ICC_EOIR1_EL1, {0}", in(reg) id64, options(nomem, nostack));
    }
}

#[inline]
pub fn dir(id: u32) {
    let id64 = u64::from(id);
    unsafe {
        asm!("msr ICC_DIR_EL1, {0}", in(reg) id64, options(nomem, nostack));
    }
}
