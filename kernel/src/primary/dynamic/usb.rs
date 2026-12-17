//! USB host-controller lease for the Driver SDK. One exclusive Usb0 owner.
//!
//! On QEMU `virt`, bind walks PCI ECAM for qemu-xhci
//! (1b36:000d) and programs BAR0 into the low PCI MMIO window.
//!
//! On `rpi_zero2w` / raspi3ap, bind publishes the fixed DWC2 core window via
//! [`kernel::usb_dwc2`]. Host channels + BOT stay in usbd.
//!
//! Op 135 maps the controller registers into the owner as EL0 Device memory. With no IOMMU,
//! `Usb0` is a trusted-DMA lease. Release halts the controller before the pool is freed.
use super::*;
#[cfg(board = "qemu_virt")]
use kernel::driver_policy::USB_BACKEND_XHCI_PCI;
use kernel::{
    bsp::aspace,
    driver_policy::{self as policy, PAGE, USB, USB_BACKEND_DWC2, USB_POOL_PAGES, usb_window_info},
};

static CPU: A = A::new(NONE);
static EVENT: A = A::new(0);
static POOL: A = A::new(0);
static POOL_PA: A = A::new(0);
/// Bus address of the pool start as the controller sees it (`dma-ranges`).
static POOL_BUS: A = A::new(0);
static POISON: A = A::new(0);
static WINDOWS: A = A::new(0);
/// Soft reset latched until unbind; hardware quiesce needs a live BAR.
static QUIESCED: A = A::new(0);
static BAR_BASE: A = A::new(0);
static BAR_SIZE: A = A::new(0);
/// 1 = xHCI PCI, 2 = DWC2 (matches `UsbBackend`).
static BACKEND: A = A::new(0);
/// Root and L3 frame of the register mapping, valid while `MAPPED` is set.
static MAP_ROOT: A = A::new(0);
static MAP_L3: A = A::new(0);
static MAPPED: A = A::new(0);

/// Longest wait for the controller to report halt.
const HALT_NS: u64 = 20_000_000;

pub(super) fn quarantined(pa: usize) -> bool {
    POISON.load(Acquire) != 0 && pa as u64 == POOL_PA.load(Acquire)
}

pub(super) fn pending() -> bool {
    EVENT.load(Acquire) != 0
}

/// Future MSI/SPI path. No GIC ITS route is wired for qemu-xhci yet.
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
    halt_and_unmap(i);
    CPU.store(NONE, Release);
    POOL.store(0, Release);
    EVENT.store(0, Release);
    WINDOWS.store(0, Release);
    QUIESCED.store(0, Release);
    BAR_BASE.store(0, Release);
    BAR_SIZE.store(0, Release);
    BACKEND.store(0, Release);
}

/// Spins until `done()` or [`HALT_NS`] passes.
fn spin_until(done: impl Fn() -> bool) -> bool {
    let end = crate::time::monotonic_ns() + HALT_NS;
    while !done() {
        if crate::time::monotonic_ns() >= end {
            return false;
        }
        core::hint::spin_loop();
    }
    true
}

fn reg_read(base: u64, off: u64) -> u32 {
    unsafe { ((base + off) as *const u32).read_volatile() }
}

fn reg_write(base: u64, off: u64, v: u32) {
    unsafe {
        ((base + off) as *mut u32).write_volatile(v);
        asm!("dsb sy", options(nostack));
    }
}

/// Stops the controller so it cannot DMA into the pool. `false` on timeout.
fn halt_controller() -> bool {
    let base = BAR_BASE.load(Acquire);
    if base == 0 {
        return true;
    }
    if BACKEND.load(Acquire) == USB_BACKEND_DWC2 {
        const HCCHAR0: u64 = 0x500;
        const CHDIS: u32 = 1 << 30;
        const CHENA: u32 = 1 << 31;
        const GAHBCFG: u64 = 0x008;
        const GRSTCTL: u64 = 0x010;
        const DMA_EN: u32 = 1 << 5;
        const CSFTRST: u32 = 1;
        for ch in 0..8 {
            let off = HCCHAR0 + 0x20 * ch;
            let v = reg_read(base, off);
            if v & CHENA != 0 {
                reg_write(base, off, v | CHDIS);
            }
        }
        reg_write(base, GAHBCFG, reg_read(base, GAHBCFG) & !DMA_EN);
        reg_write(base, GRSTCTL, CSFTRST);
        spin_until(|| reg_read(base, GRSTCTL) & CSFTRST == 0)
    } else {
        const USBCMD_RS: u32 = 1;
        const USBSTS_HCH: u32 = 1;
        let op = u64::from(reg_read(base, 0) & 0xff);
        reg_write(base, op, reg_read(base, op) & !USBCMD_RS);
        spin_until(|| reg_read(base, op + 4) & USBSTS_HCH != 0)
    }
}

/// Halts the controller, unmaps the register window and frees its page table.
fn halt_and_unmap(i: usize) {
    if MAPPED.load(Acquire) == 0 {
        return;
    }
    if halt_controller() {
        kernel::bsp::uart::puts("usb: hc halted\n");
    } else {
        POISON.store(1, Release);
        kernel::bsp::uart::puts("usb: hc halt timeout, pool quarantined\n");
    }
    let (root, l3) = (MAP_ROOT.load(Acquire), MAP_L3.load(Acquire) as usize);
    {
        let _g = transaction();
        unsafe { aspace::driver_remove(root, i + 1) }
    }
    unsafe { ram::give(l3, 1) };
    MAPPED.store(0, Release);
}

fn quiesce() {
    // Without MSI we cannot wait for HC halt; clear soft state so a dead owner
    // cannot wake a peer. BAR MMIO stays mapped until the next bind.
    QUIESCED.store(1, Release);
    EVENT.store(0, Release);
    unsafe { asm!("dsb sy", options(nostack)) }
}

/// Translate the pool through the DTB `dma-ranges` window (identity on `virt`).
fn pool_bus(pa: u64) -> Result<u64, u64> {
    #[cfg(board = "rpi_zero2w")]
    let Some(range) = kernel::bsp::usb::dma_range() else {
        kernel::bsp::uart::puts("usb: no dma-ranges\n");
        return Err(5);
    };
    #[cfg(not(board = "rpi_zero2w"))]
    let range = kernel::DmaRange::IDENTITY;
    let Some(bus) = range.to_bus(pa, USB_POOL_PAGES as u64 * 4096) else {
        kernel::bsp::uart::puts("usb: dma window rejects pool\n");
        return Err(5);
    };
    #[cfg(board = "rpi_zero2w")]
    kernel::bsp::usb::log_dma_bus(bus);
    Ok(bus)
}

fn bind(pid: u64, pool: u64) -> Result<u64, u64> {
    if POISON.load(Acquire) != 0 || CPU.load(Acquire) != NONE {
        return Err(2);
    }
    let (base, size, backend) = {
        #[cfg(board = "qemu_virt")]
        {
            let bar = unsafe { kernel::hal::qemu_virt::pci::probe_xhci_bar0() }.ok_or(5u64)?;
            (bar.base, bar.size, USB_BACKEND_XHCI_PCI)
        }
        #[cfg(board = "rpi_zero2w")]
        {
            (
                kernel::usb_dwc2::MMIO_BASE,
                kernel::usb_dwc2::MMIO_SIZE,
                USB_BACKEND_DWC2,
            )
        }
    };
    let pa = {
        let mut g = transaction();
        shm::dma_owner(&mut g, pid, pool, USB_POOL_PAGES, true)?
    };
    let bus = pool_bus(pa as u64)?;
    POOL_PA.store(pa as u64, Release);
    POOL_BUS.store(bus, Release);
    POOL.store(pool, Release);
    EVENT.store(0, Release);
    QUIESCED.store(0, Release);
    BAR_BASE.store(base, Release);
    BAR_SIZE.store(size, Release);
    WINDOWS.store(1, Release);
    BACKEND.store(backend, Release);
    CPU.store(sched::cpu_id() as u64, Release);
    Ok(backend)
}

fn window(index: u64) -> Result<u64, u64> {
    if index >= WINDOWS.load(Acquire) {
        return Err(3);
    }
    let size = BAR_SIZE.load(Acquire) as u32;
    let live = size != 0 && BAR_BASE.load(Acquire) != 0;
    if BACKEND.load(Acquire) == USB_BACKEND_DWC2 {
        Ok(kernel::usb_dwc2::live_dwc2_window())
    } else {
        Ok(usb_window_info(size, 1, false, live))
    }
}

fn bus_addr(offset: u64, len: u64) -> Result<u64, u64> {
    if CPU.load(Acquire) == NONE {
        return Err(8);
    }
    let off = policy::usb_bus_offset(USB_POOL_PAGES as u64, offset, len)?;
    Ok(POOL_BUS.load(Acquire) + off as u64)
}

/// Maps the controller registers into the owner. Leader only, once per bind.
fn map_window(i: usize, index: u64) -> Result<u64, u64> {
    if CPU.load(Acquire) == NONE || QUIESCED.load(Acquire) != 0 {
        return Err(8);
    }
    if index >= WINDOWS.load(Acquire) {
        return Err(3);
    }
    if MAPPED.load(Acquire) != 0 {
        return Err(2);
    }
    let (base, size) = (BAR_BASE.load(Acquire), BAR_SIZE.load(Acquire));
    if base == 0 || base % PAGE as u64 != 0 {
        return Err(5);
    }
    let pages = policy::usb_window_pages(size)?;
    let l3 = ram::take(1).ok_or(12u64)?;
    let root = unsafe { (*tcb(i)).root & 0xffff_ffff };
    let va = {
        let _g = transaction();
        unsafe { aspace::driver_install_device(root, l3, base, pages) }
    };
    MAP_ROOT.store(root, Release);
    MAP_L3.store(l3 as u64, Release);
    MAPPED.store(1, Release);
    kernel::bsp::uart::puts("usb: window mapped pages=");
    kernel::bsp::uart::put_u64_decimal(pages as u64);
    kernel::bsp::uart::puts("\n");
    Ok(va)
}

pub(super) fn call(i: usize, op: u64, a: u64, b: u64, _c: u64) -> Result<u64, u64> {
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
        135 => map_window(i, a),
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
