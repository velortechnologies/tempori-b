//! Driver SDK v1. One exclusive device assigned before resume. No PA API.
use super::Selector;
use super::{caps::invoke, process::Pid, shm::Handle};
#[repr(u64)]
#[derive(Clone, Copy)]
pub enum Device {
    Uart1 = 1,
    FwCfg = 2,
    Virtio0 = 3,
    /// USB host controller (qemu-xhci PCI stand-in or DWC2 catalogue).
    Usb0 = 4,
}
pub fn grant(pid: Pid, device: Device) -> Result<(), u64> {
    invoke(Selector::DRIVER_GRANT, pid, device as u64, 0).map(|_| ())
}
/// A mapped register window and an interrupt endpoint for this process.
pub struct Mmio(*mut u32);
pub struct Irq(());
pub struct Uart1;
impl Uart1 {
    pub fn bind() -> Result<(Mmio, Irq), u64> {
        invoke(Selector::UART_BIND, 0, 0, 0).map(|va| (Mmio(va as *mut u32), Irq(())))
    }
}
impl Mmio {
    /// Device register offsets in bytes. Only aligned words in this page.
    /// # Safety
    /// The caller must follow device register semantics and serialize access.
    pub unsafe fn read(&self, off: usize) -> u32 {
        assert!(off < 4096 && off % 4 == 0);
        unsafe { self.0.add(off / 4).read_volatile() }
    }
    /// # Safety
    /// Same device register and ordering contract as read.
    pub unsafe fn write(&self, off: usize, value: u32) {
        assert!(off < 4096 && off % 4 == 0);
        unsafe { self.0.add(off / 4).write_volatile(value) }
    }
}
impl Irq {
    pub fn unmask(&self) -> Result<(), u64> {
        invoke(Selector::IRQ_UNMASK, 0, 0, 0).map(|_| ())
    }
    pub fn mask(&self) -> Result<(), u64> {
        invoke(Selector::IRQ_MASK, 0, 0, 0).map(|_| ())
    }
    pub fn wait(&self, deadline_ns: u64) -> Result<u64, u64> {
        invoke(Selector::IRQ_WAIT, deadline_ns, 0, 0)
    }
    /// Deassert the device source first. A stale event cannot rearm the line.
    pub fn ack(&self, event: u64) -> Result<(), u64> {
        invoke(Selector::IRQ_ACK, event, 0, 0).map(|_| ())
    }
}
pub struct DmaBuffer {
    base: *mut u8,
    len: usize,
}
impl DmaBuffer {
    pub fn alloc(pages: usize) -> Result<Self, u64> {
        invoke(Selector::DMA_ALLOC, pages as u64, 0, 0).map(|a| Self {
            base: a as *mut u8,
            len: pages * 4096,
        })
    }
    pub fn as_ptr(&self) -> *mut u8 {
        self.base
    }
    pub fn bytes(&self) -> usize {
        self.len
    }
    /// Bounded QEMU coherent test transport, not a generic bus address.
    pub fn fw_signature(&mut self, offset: usize, len: usize) -> Result<usize, u64> {
        invoke(Selector::DMA_FW_SIGNATURE, offset as u64, len as u64, 0).map(|n| n as usize)
    }
    pub fn free(self) -> Result<(), u64> {
        invoke(Selector::DMA_FREE, 0, 0, 0).map(|_| ())
    }
}

/// Pages the USB host lease expects in the private DMA pool (rings + contexts).
pub const USB_POOL_PAGES: usize = 16;

#[repr(u64)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum UsbBackend {
    /// qemu-xhci / VL805 path — BAR0 via PCI ECAM; MSI still pending.
    XhciPci = 1,
    /// Synopsys DWC2 fixed MMIO (Zero 2 W / raspi3ap).
    Dwc2 = 2,
}

/// One window descriptor from the closed USB resource catalogue.
#[derive(Clone, Copy)]
pub struct UsbWindow {
    pub index: u64,
    /// Byte length; zero means unknown until BAR discovery.
    pub size: u32,
    /// 1 = xHCI BAR0 composite, 2 = DWC2 core (see docs/usb-leases.md).
    pub kind: u8,
    pub fixed_pa: bool,
    pub mmio_live: bool,
}

/// Device-memory register window owned by this process. Offsets in bytes.
pub struct Regs {
    base: *mut u32,
    len: usize,
}

impl Regs {
    /// Reads the 32-bit register at `off`.
    ///
    /// # Panics
    /// Panics when `off` is unaligned or outside the window.
    pub fn read32(&self, off: u64) -> u32 {
        unsafe { self.reg(off).read_volatile() }
    }

    /// Writes the 32-bit register at `off`.
    ///
    /// # Panics
    /// Panics when `off` is unaligned or outside the window.
    pub fn write32(&self, off: u64, value: u32) {
        unsafe { self.reg(off).write_volatile(value) }
    }

    /// Window length in bytes.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Indicates whether the window is empty.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn reg(&self, off: u64) -> *mut u32 {
        assert!(
            off % 4 == 0 && (off as usize) < self.len,
            "register offset outside window"
        );
        unsafe { self.base.add(off as usize / 4) }
    }
}

/// Bound USB host-controller lease. On qemu_virt, bind programs qemu-xhci BAR0.
pub struct UsbHost {
    backend: UsbBackend,
}
impl UsbHost {
    /// Pin a private SHM pool (`USB_POOL_PAGES`) for rings and device contexts.
    pub fn bind(pool: Handle) -> Result<Self, u64> {
        let b = invoke(Selector::USB_BIND, pool.token(), 0, 0)?;
        let backend = match b {
            1 => UsbBackend::XhciPci,
            2 => UsbBackend::Dwc2,
            _ => return Err(5),
        };
        Ok(Self { backend })
    }
    pub fn backend(&self) -> UsbBackend {
        self.backend
    }
    pub fn window_count(&self) -> Result<u64, u64> {
        invoke(Selector::USB_COUNT, 0, 0, 0)
    }
    pub fn window(&self, index: u64) -> Result<UsbWindow, u64> {
        let w = invoke(Selector::USB_INFO, index, 0, 0)?;
        Ok(UsbWindow {
            index,
            size: w as u32,
            kind: ((w >> 32) & 0xff) as u8,
            fixed_pa: (w >> 40) & 1 != 0,
            mmio_live: (w >> 41) & 1 != 0,
        })
    }
    /// Maps controller window `window` into this process as Device memory.
    ///
    /// The kernel grants the mapping under the exclusive `Usb0` lease and halts the controller on
    /// release.
    pub fn map(&self, window: u64) -> Result<Regs, u64> {
        let size = self.window(window)?.size as usize;
        let va = invoke(Selector::USB_MAP, window, 0, 0)?;
        Ok(Regs {
            base: va as *mut u32,
            len: size,
        })
    }
    /// Bus address, as the controller sees it, for a page-aligned span inside the pinned pool.
    pub fn bus_addr(&self, offset: usize, len: usize) -> Result<u64, u64> {
        invoke(Selector::USB_BUS, offset as u64, len as u64, 0)
    }
    /// Blocks until the controller IRQ fires or the absolute `deadline_ns` passes.
    ///
    /// Returns the event sequence to pass to [`Self::ack()`]. `Err(6)` means the deadline passed.
    pub fn wait(&self, deadline_ns: u64) -> Result<u64, u64> {
        invoke(Selector::USB_WAIT, deadline_ns, 0, 0)
    }

    /// Re-arms the controller line for `event`. Clear the device interrupt source first.
    pub fn ack(&self, event: u64) -> Result<(), u64> {
        invoke(Selector::USB_ACK, event, 0, 0).map(|_| ())
    }
    /// Soft quiesce + unpin. Hardware HC halt needs a live MMIO window.
    pub fn reset(self) -> Result<(), u64> {
        invoke(Selector::USB_RESET, 0, 0, 0).map(|_| ())
    }
}
