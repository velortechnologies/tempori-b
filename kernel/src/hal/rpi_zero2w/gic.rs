//! BCM2836 local interrupt controller shim exposed as `bsp::gic`.
//!
//! Routes the non-secure physical timer (`CNTPNSIRQ`) to core 0 and synthesizes
//! a GIC-like IAR value of [`super::PPI_ARCH_TIMER`] so `irq_dispatch_rust` can
//! reuse the existing timer path. There is no distributor EOI on this silicon.

use super::{LOCAL_BASE, PPI_ARCH_TIMER};
use crate::mmio;

/// Core 0 timer IRQ control — bit1 = CNTPNSIRQ (non-secure physical timer).
const CORE0_TIMER_IRQCNTL: u64 = LOCAL_BASE + 0x40;
/// Core 0 IRQ source — bit1 set while CNTPNSIRQ is pending.
const CORE0_IRQ_SOURCE: u64 = LOCAL_BASE + 0x60;

const CNTPNS_BIT: u32 = 1 << 1;

pub fn init() {
    init_local();
}

/// Enable NS physical timer IRQ delivery on this core's local controller.
pub fn init_local() {
    mmio::write32(CORE0_TIMER_IRQCNTL, CNTPNS_BIT);
}

#[inline]
pub fn iar1() -> u32 {
    let src = mmio::read32(CORE0_IRQ_SOURCE);
    if src & CNTPNS_BIT != 0 {
        PPI_ARCH_TIMER
    } else {
        1023
    }
}

#[inline]
pub fn eoir1(_id: u32) {
    // Local timer IRQs clear when the guest reprograms / acks CNTP_*; no EOI reg.
}

#[inline]
pub fn dir(_id: u32) {}

/// No SGI mailbox on BCM2836 local IC for this bring-up.
pub fn enable_mail() {}
