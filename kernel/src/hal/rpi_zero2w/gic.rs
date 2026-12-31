//! BCM2836 local interrupt controller shim exposed as `bsp::gic`.
//!
//! Routes the non-secure physical timer (`CNTPNSIRQ`) to the current core and
//! synthesizes a GIC-like IAR value of [`super::PPI_ARCH_TIMER`] so
//! `irq_dispatch_rust` can reuse the existing timer path. Mailbox 0 is used as
//! the Shared-PE "mail" IPI stand-in ([`MAIL_SGI`]). There is no distributor EOI.

use super::{LOCAL_BASE, PPI_ARCH_TIMER};
use crate::mmio;
use core::arch::asm;

/// Core timer IRQ control base — +4*core; bit1 = CNTPNSIRQ (NS physical timer).
const TIMER_IRQCNTL: u64 = LOCAL_BASE + 0x40;
/// Core mailbox IRQ control — +4*core; bit0 = mailbox 0.
const MBOX_IRQCNTL: u64 = LOCAL_BASE + 0x50;
/// Core IRQ source — +4*core.
const IRQ_SOURCE: u64 = LOCAL_BASE + 0x60;
/// Mailbox 0 write-set — +0x10*core.
const MBOX0_SET: u64 = LOCAL_BASE + 0x80;
/// Mailbox 0 read/clear — +0x10*core.
const MBOX0_CLR: u64 = LOCAL_BASE + 0xc0;

const CNTPNS_BIT: u32 = 1 << 1;
const MAILBOX0_BIT: u32 = 1 << 4;
/// Core IRQ source: GPU interrupt line (ARMCTRL).
const GPU_BIT: u32 = 1 << 8;

/// Synthetic IAR id for mailbox-0 IPI (matches virt/rpi4 `MAIL_SGI` usage).
pub const MAIL_SGI: u32 = 1;

fn core_id() -> u64 {
    let mpidr: u64;
    unsafe {
        asm!("mrs {}, mpidr_el1", out(reg) mpidr, options(nostack));
    }
    mpidr & 0xff
}

pub fn init() {
    #[cfg(feature = "smp")]
    spi::init();
    init_local();
}

/// Enable NS physical timer IRQ delivery on this core's local controller.
pub fn init_local() {
    let core = core_id();
    mmio::write32(TIMER_IRQCNTL + 4 * core, CNTPNS_BIT);
}

#[inline]
pub fn iar1() -> u32 {
    let core = core_id();
    let src = mmio::read32(IRQ_SOURCE + 4 * core);
    if src & CNTPNS_BIT != 0 {
        PPI_ARCH_TIMER
    } else if src & MAILBOX0_BIT != 0 {
        // Clear mailbox 0 so the level does not re-fire. The barrier keeps later reads of the
        // state behind the mail after the clear, else a mail that lands between them is lost.
        mmio::write32(MBOX0_CLR + 0x10 * core, !0);
        unsafe { asm!("dsb sy", options(nostack)) }
        if cfg!(feature = "smp") {
            MAIL_SGI
        } else {
            1023
        }
    } else if src & GPU_BIT != 0 {
        #[cfg(feature = "smp")]
        return spi::pending();
        #[cfg(not(feature = "smp"))]
        1023
    } else {
        1023
    }
}

#[inline]
pub fn eoir1(_id: u32) {
    // Local timer / mailbox IRQs clear in hardware or via MBOX clear above.
}

#[inline]
pub fn dir(_id: u32) {}

/// Enable mailbox-0 IRQ delivery on this core (Shared PE mail path).
#[cfg(feature = "smp")]
pub fn enable_mail() {
    let core = core_id();
    mmio::write32(MBOX_IRQCNTL + 4 * core, 1);
}

/// Raise mailbox-0 on `cpu` (Shared-PE poke / mail IPI).
#[cfg(feature = "smp")]
pub fn send_mail(cpu: usize) {
    assert!(cpu < 4);
    unsafe {
        asm!("dsb ishst", options(nostack));
    }
    mmio::write32(MBOX0_SET + 0x10 * cpu as u64, 1);
}

/// Stub PL011#1 IRQ helpers so `primary/dynamic/driver` compiles on Zero.
/// Device UART leases are not used on this board; Usb0 grant does not touch them.
#[cfg(feature = "smp")]
pub mod uart1 {
    pub const IRQ: u32 = 1022;
    pub fn mask() {}
    pub fn unmask() {}
    pub fn clear() {}
    pub fn route(_cpu: usize) {}
}

/// GPU interrupt lines on the legacy ARMCTRL, by synthetic INTID.
#[cfg(feature = "smp")]
pub mod spi {
    use super::*;
    use crate::armctrl;

    /// GPU IRQ routing — bits 1:0 pick the core for IRQ, bits 3:2 for FIQ.
    const GPU_INT_ROUTING: u64 = LOCAL_BASE + 0x0c;
    /// Core that takes every GPU IRQ. The register steers all lines together, so an owner on
    /// another core cannot move it. Dynamic profiles always have a shared core 1.
    const GPU_IRQ_CORE: u32 = 1;
    /// Pending, enable and disable banks: `+0` holds GPU IRQs 0..31, `+4` holds 32..63.
    const PENDING: u64 = super::super::ARMCTRL_IC_BASE + 0x04;
    const ENABLE: u64 = super::super::ARMCTRL_IC_BASE + 0x10;
    const DISABLE: u64 = super::super::ARMCTRL_IC_BASE + 0x1c;
    /// ARM-side sources (`basic` bank).
    const DISABLE_BASIC: u64 = super::super::ARMCTRL_IC_BASE + 0x24;
    const FIQ_CONTROL: u64 = super::super::ARMCTRL_IC_BASE + 0x0c;

    /// Masks all lines and steers them to core 1. Firmware can leave lines enabled. No owner exists
    /// yet, so none may fire.
    pub(super) fn init() {
        mmio::write32(FIQ_CONTROL, 0);
        for bank in [DISABLE, DISABLE + 4, DISABLE_BASIC] {
            mmio::write32(bank, !0);
        }
        mmio::write32(GPU_INT_ROUTING, GPU_IRQ_CORE);
    }

    /// INTID of a pending line, or 1023.
    pub(super) fn pending() -> u32 {
        armctrl::decode(mmio::read32(PENDING), mmio::read32(PENDING + 4))
    }

    fn write(base: u64, intid: u32) {
        let (bank, bit) = armctrl::bank(intid).expect("not a GPU interrupt");
        mmio::write32(base + 4 * bank, bit);
    }

    /// Masks the line.
    pub fn mask(intid: u32) {
        write(DISABLE, intid);
        unsafe { asm!("dsb sy", options(nostack)) }
    }

    /// Unmasks the line. It fires on core 1, whichever core owns the device.
    pub fn unmask(intid: u32) {
        unsafe { asm!("dsb sy", options(nostack)) }
        write(ENABLE, intid);
    }
}
