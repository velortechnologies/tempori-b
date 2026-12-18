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

/// GPU IRQ routing — bits 1:0 pick the core for IRQ, bits 3:2 for FIQ.
#[cfg(feature = "smp")]
const GPU_INT_ROUTING: u64 = LOCAL_BASE + 0x0c;
/// ARMCTRL pending-1 (GPU IRQs 0..31).
#[cfg(feature = "smp")]
const ARMCTRL_PENDING1: u64 = super::ARMCTRL_IC_BASE + 0x04;
/// ARMCTRL enable-1 / disable-1 (GPU IRQs 0..31).
#[cfg(feature = "smp")]
const ARMCTRL_ENABLE1: u64 = super::ARMCTRL_IC_BASE + 0x10;
#[cfg(feature = "smp")]
const ARMCTRL_DISABLE1: u64 = super::ARMCTRL_IC_BASE + 0x1c;

const CNTPNS_BIT: u32 = 1 << 1;
const MAILBOX0_BIT: u32 = 1 << 4;
/// Core IRQ source: GPU interrupt line (ARMCTRL).
#[cfg(feature = "smp")]
const GPU_BIT: u32 = 1 << 8;

/// Synthetic IAR id for mailbox-0 IPI (matches virt/rpi4 `MAIL_SGI` usage).
#[cfg(feature = "smp")]
pub const MAIL_SGI: u32 = 1;

fn core_id() -> u64 {
    let mpidr: u64;
    unsafe {
        asm!("mrs {}, mpidr_el1", out(reg) mpidr, options(nostack));
    }
    mpidr & 0xff
}

pub fn init() {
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
        // Clear mailbox 0 so the level does not re-fire.
        mmio::write32(MBOX0_CLR + 0x10 * core, !0);
        #[cfg(feature = "smp")]
        {
            MAIL_SGI
        }
        #[cfg(not(feature = "smp"))]
        {
            1023
        }
    } else if gpu_irq(src) {
        usb_irq(src)
    } else {
        1023
    }
}

#[cfg(feature = "smp")]
fn gpu_irq(src: u32) -> bool {
    src & GPU_BIT != 0
}

#[cfg(not(feature = "smp"))]
fn gpu_irq(_src: u32) -> bool {
    false
}

#[cfg(feature = "smp")]
fn usb_irq(src: u32) -> u32 {
    crate::driver_policy::zero_decode_irq(src, mmio::read32(ARMCTRL_PENDING1))
}

#[cfg(not(feature = "smp"))]
fn usb_irq(_src: u32) -> u32 {
    1023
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

/// DWC2 on the legacy ARMCTRL: GPU IRQ 9, steered to one core by the BCM2836 routing register.
#[cfg(feature = "smp")]
pub mod usb {
    use super::*;

    /// Synthetic INTID reported by [`iar1()`].
    pub const IRQ: u32 = crate::driver_policy::ZERO_USB_IRQ;
    const BIT: u32 = 1 << 9;

    /// Masks the line.
    pub fn mask() {
        mmio::write32(ARMCTRL_DISABLE1, BIT);
        unsafe { asm!("dsb sy", options(nostack)) }
    }

    /// Unmasks the line.
    pub fn unmask() {
        unsafe { asm!("dsb sy", options(nostack)) }
        mmio::write32(ARMCTRL_ENABLE1, BIT);
    }

    /// Steers GPU IRQs to `cpu`. Leaves the line masked.
    pub fn route(cpu: usize) {
        assert!(cpu < 4);
        mask();
        mmio::write32(GPU_INT_ROUTING, cpu as u32);
    }
}
