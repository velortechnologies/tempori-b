//! USB host-controller lease for the Driver SDK. One exclusive Usb0 owner.
//!
//! On QEMU `virt` the catalogue describes qemu-xhci (PCI BAR0 + MSI). BAR
//! discovery and IRQ routing are not mediated yet — bind still pins a private
//! DMA pool and publishes identity bus addresses. DWC2 fixed MMIO is catalogued
//! for the Zero path but not activated on this board. See docs/usb-leases.md.
use super::*;
use kernel::driver_policy::{self as policy, USB, USB_BACKEND_XHCI_PCI, USB_POOL_PAGES};

static CPU: A = A::new(NONE);
static EVENT: A = A::new(0);
static POOL: A = A::new(0);
static POOL_PA: A = A::new(0);
static POISON: A = A::new(0);
static WINDOWS: A = A::new(0);
/// Soft reset latched until unbind; hardware quiesce needs a live BAR.
static QUIESCED: A = A::new(0);

pub(super) fn quarantined(pa: usize) -> bool {
    POISON.load(Acquire) != 0 && pa as u64 == POOL_PA.load(Acquire)
}

pub(super) fn pending() -> bool {
    EVENT.load(Acquire) != 0
}

/// Future MSI/SPI path. No GIC source is wired for qemu-xhci yet.
#[allow(dead_code)]
pub(crate) fn interrupt() {
    if CPU.load(Acquire) == sched::cpu_id() as u64 {
        EVENT.store(1, Release)
    }
}

pub(super) fn cleanup(i: usize) {
    let pid = DIR[i].pid.load(Acquire);
    if driver::device(pid) != Some(USB) || CPU.load(Acquire) == NONE {
        return;
    }
    quiesce();
    CPU.store(NONE, Release);
    POOL.store(0, Release);
    EVENT.store(0, Release);
    WINDOWS.store(0, Release);
    QUIESCED.store(0, Release);
}

fn quiesce() {
    // Without a mapped BAR we cannot stop the HC DMA engine. Latch soft state
    // so a subsequent bind refuses until reboot if poison was set, and clear
    // the event latch so a dead owner cannot wake a peer.
    QUIESCED.store(1, Release);
    EVENT.store(0, Release);
    unsafe { asm!("dsb sy", options(nostack)) }
}

fn bind(pid: u64, pool: u64) -> Result<u64, u64> {
    if POISON.load(Acquire) != 0 || CPU.load(Acquire) != NONE {
        return Err(2);
    }
    let pa = {
        let mut g = transaction();
        shm::dma_owner(&mut g, pid, pool, USB_POOL_PAGES, true)?
    };
    POOL_PA.store(pa as u64, Release);
    POOL.store(pool, Release);
    EVENT.store(0, Release);
    QUIESCED.store(0, Release);
    // One logical BAR0 window until PCI splits CAP/OP/RT/DB.
    WINDOWS.store(1, Release);
    CPU.store(sched::cpu_id() as u64, Release);
    Ok(USB_BACKEND_XHCI_PCI)
}

fn window(index: u64) -> Result<u64, u64> {
    if index >= WINDOWS.load(Acquire) {
        return Err(3);
    }
    // bits[0..32)=size (0 = unknown until PCI BAR), [32..40)=kind (1 = BAR0),
    // bit40=fixed_pa, bit41=mmio_live.
    let size = 0u64;
    let kind = 1u64;
    Ok(size | (kind << 32))
}

fn bus_addr(offset: u64, len: u64) -> Result<u64, u64> {
    if CPU.load(Acquire) == NONE {
        return Err(8);
    }
    let off = policy::usb_bus_offset(USB_POOL_PAGES as u64, offset, len)?;
    Ok(POOL_PA.load(Acquire) + off as u64)
}

fn mmio(_write: bool, window: u64, _off: u64, _val: u64) -> Result<u64, u64> {
    if CPU.load(Acquire) == NONE || QUIESCED.load(Acquire) != 0 {
        return Err(8);
    }
    if window >= WINDOWS.load(Acquire) {
        return Err(3);
    }
    // PCI BAR not programmed — refuse until a kernel PCI path lands.
    Err(5)
}

pub(super) fn call(i: usize, op: u64, a: u64, b: u64, c: u64) -> Result<u64, u64> {
    let pid = DIR[i].pid.load(Acquire);
    if !leader(i) || driver::device(pid) != Some(USB) {
        return Err(8);
    }
    if op == 132 {
        return bind(pid, a);
    }
    if CPU.load(Acquire) != sched::cpu_id() as u64 {
        return Err(8);
    }
    match op {
        133 => Ok(WINDOWS.load(Acquire)),
        134 => window(a),
        135 => mmio(false, a, b, 0),
        136 => mmio(true, a, b, c).map(|_| 0),
        137 => bus_addr(a, if b == 0 { 4096 } else { b }),
        138 => {
            wait(i, Block::Usb, a)?;
            Ok(EVENT.swap(0, AcqRel))
        }
        139 => {
            cleanup(i);
            if POISON.load(Acquire) != 0 {
                Err(5)
            } else {
                Ok(0)
            }
        }
        _ => Err(8),
    }
}
