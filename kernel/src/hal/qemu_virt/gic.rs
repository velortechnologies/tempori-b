//! GICv3 distributor + redistributors on QEMU `virt`.

use core::arch::asm;

use super::{GICD_BASE, GICR_BASE, GICR_SGI_OFFSET, PPI_ARCH_TIMER};
use crate::mmio;

fn sgi_frame(cpu: u64) -> u64 {
    GICR_BASE + cpu * 0x2_0000 + GICR_SGI_OFFSET
}

pub fn init() {
    // QEMU virt (secure=off): single security state. Enable Group 1,
    // not Group 0. Preserve the affinity routing mode set by the machine.
    let ctlr = mmio::read32(GICD_BASE);
    mmio::write32(GICD_BASE, ctlr | (1 << 1));
    while mmio::read32(GICD_BASE) & (1 << 31) != 0 {
        core::hint::spin_loop();
    }

    // External devices belong to CPU0. Leave all SPIs masked until a
    // driver opts in. Affinity 0 routes to PE0 on the virt machine.
    let limit = (32 * ((mmio::read32(GICD_BASE + 4) & 31) + 1)).min(1020);
    for id in (32..limit).step_by(32) {
        mmio::write32(GICD_BASE + 0x180 + u64::from(id / 32) * 4, u32::MAX);
    }
    while mmio::read32(GICD_BASE) & (1 << 31) != 0 {
        core::hint::spin_loop();
    }
    for id in 32..limit {
        let reg = GICD_BASE + 0x6000 + 8 * u64::from(id);
        unsafe {
            core::ptr::write_volatile(reg as *mut u64, 0);
        }
    }
    init_local(0);
}

pub fn init_local(cpu: usize) {
    let redistributor = sgi_frame(cpu as u64) - GICR_SGI_OFFSET;
    let waker = redistributor + 0x14;
    mmio::write32(waker, mmio::read32(waker) & !2);
    while mmio::read32(waker) & 4 != 0 {
        core::hint::spin_loop();
    }
    let sgi = sgi_frame(cpu as u64);
    mmio::write32(sgi + 0x180, u32::MAX);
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

#[cfg(feature = "smp")]
pub const MAIL_SGI: u32 = 1;
#[cfg(feature = "smp")]
pub fn enable_mail() {
    let mpidr: u64;
    unsafe {
        asm!("mrs {}, mpidr_el1",out(reg)mpidr,options(nostack));
    }
    let frame = sgi_frame(mpidr & 0xff);
    let pri = frame + 0x400;
    mmio::write32(pri, (mmio::read32(pri) & !0xff00) | 0x8000);
    mmio::write32(frame + 0x100, 1 << MAIL_SGI);
    unsafe {
        asm!("dsb sy", "isb", options(nostack));
    }
}
#[cfg(feature = "smp")]
pub fn send_mail(cpu: usize) {
    // QEMU virt: one affinity group, target list bit = Aff0.
    let value = (u64::from(MAIL_SGI) << 24) | (1u64 << cpu);
    unsafe {
        asm!("dsb ishst","msr ICC_SGI1R_EL1, {}","isb",in(reg)value,options(nostack));
    }
}

/// Only the opt-in virt PL011#1. Group1, level high, one shared PE.
#[cfg(feature = "smp")]
pub mod uart1 {
    use super::*;
    pub const IRQ: u32 = 40;
    const BIT: u32 = 1 << 8;
    fn sync() {
        while mmio::read32(GICD_BASE) & (1 << 31) != 0 {
            core::hint::spin_loop()
        }
        unsafe { asm!("dsb sy", "isb", options(nostack)) }
    }
    pub fn mask() {
        mmio::write32(GICD_BASE + 0x184, BIT);
        sync()
    }
    pub fn unmask() {
        unsafe { asm!("dsb sy", options(nostack)) }
        mmio::write32(GICD_BASE + 0x104, BIT);
        sync()
    }
    pub fn clear() {
        mmio::write32(GICD_BASE + 0x284, BIT);
        sync()
    }
    pub fn route(cpu: usize) {
        assert!((1..8).contains(&cpu));
        mask();
        let set = |off, clear: u32, set: u32| {
            let reg = GICD_BASE + off;
            mmio::write32(reg, (mmio::read32(reg) & !clear) | set);
        };
        set(0x84u64, 0, BIT);
        set(0x428, 255, 0x60);
        set(0xc08, 3 << 16, 0);
        unsafe {
            core::ptr::write_volatile(
                (GICD_BASE + 0x6000 + 8 * IRQ as u64) as *mut u64,
                cpu as u64,
            )
        };
        clear();
    }
}

/// virtio-mmio-bus.0: SPI16, rising edge, separate from UART1.
#[cfg(feature = "smp")]
pub mod virtio0 {
    use super::*;
    pub const IRQ: u32 = 48;
    const BIT: u32 = 1 << 16;
    fn sync() {
        while mmio::read32(GICD_BASE) & (1 << 31) != 0 {
            core::hint::spin_loop()
        }
        unsafe { asm!("dsb sy", "isb", options(nostack)) }
    }
    pub fn mask() {
        mmio::write32(GICD_BASE + 0x184, BIT);
        sync();
        mmio::write32(GICD_BASE + 0x284, BIT);
        sync();
    }
    pub fn route(cpu: usize) {
        assert!((1..8).contains(&cpu));
        mask();
        let set = |off: u64, clear: u32, set: u32| {
            let reg = GICD_BASE + off;
            mmio::write32(reg, (mmio::read32(reg) & !clear) | set);
        };
        set(0x84, 0, BIT);
        set(0x430, 255, 0x60);
        set(0xc0c, 3, 2);
        unsafe {
            core::ptr::write_volatile(
                (GICD_BASE + 0x6000 + 8 * IRQ as u64) as *mut u64,
                cpu as u64,
            )
        };
        sync();
        mmio::write32(GICD_BASE + 0x104, BIT);
        sync()
    }
}

/// Level-sensitive SPI with a runtime INTID, for PCI INTx routed through the DTB.
#[cfg(feature = "smp")]
pub mod spi {
    use super::*;

    fn bit(intid: u32) -> u32 {
        1 << (intid % 32)
    }

    fn word(base: u64, intid: u32) -> u64 {
        GICD_BASE + base + u64::from(intid / 32) * 4
    }

    fn sync() {
        while mmio::read32(GICD_BASE) & (1 << 31) != 0 {
            core::hint::spin_loop()
        }
        unsafe { asm!("dsb sy", "isb", options(nostack)) }
    }

    /// Masks the line.
    pub fn mask(intid: u32) {
        mmio::write32(word(0x180, intid), bit(intid));
        sync()
    }

    /// Unmasks the line.
    pub fn unmask(intid: u32) {
        unsafe { asm!("dsb sy", options(nostack)) }
        mmio::write32(word(0x100, intid), bit(intid));
        sync()
    }

    /// Clears a latched pending state.
    pub fn clear(intid: u32) {
        mmio::write32(word(0x280, intid), bit(intid));
        sync()
    }

    /// Group 1, priority `0x60`, level-sensitive, routed to `cpu`. Leaves the line masked.
    pub fn route(intid: u32, cpu: usize) {
        assert!((32..1020).contains(&intid) && (1..8).contains(&cpu));
        mask(intid);
        let rmw = |reg: u64, clear: u32, set: u32| {
            mmio::write32(reg, (mmio::read32(reg) & !clear) | set);
        };
        rmw(word(0x80, intid), 0, bit(intid));
        let shift = (intid % 4) * 8;
        rmw(
            GICD_BASE + 0x400 + u64::from(intid / 4) * 4,
            0xff << shift,
            0x60 << shift,
        );
        let cfg = (intid % 16) * 2;
        rmw(GICD_BASE + 0xc00 + u64::from(intid / 16) * 4, 3 << cfg, 0);
        unsafe {
            core::ptr::write_volatile(
                (GICD_BASE + 0x6000 + 8 * u64::from(intid)) as *mut u64,
                cpu as u64,
            )
        };
        clear(intid);
    }
}
