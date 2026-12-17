//! Driver SDK v1. One exclusive device assigned before resume. No PA API.
use super::{caps::invoke, process::Pid};
#[repr(u64)]
#[derive(Clone, Copy)]
pub enum Device {
    Uart1 = 1,
    FwCfg = 2,
    Virtio0 = 3,
}
pub fn grant(pid: Pid, device: Device) -> Result<(), u64> {
    invoke(100, pid, device as u64, 0).map(|_| ())
}
/// A mapped register window and an interrupt endpoint for this process.
pub struct Mmio(*mut u32);
pub struct Irq(());
pub struct Uart1;
impl Uart1 {
    pub fn bind() -> Result<(Mmio, Irq), u64> {
        invoke(101, 0, 0, 0).map(|va| (Mmio(va as *mut u32), Irq(())))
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
        invoke(102, 0, 0, 0).map(|_| ())
    }
    pub fn mask(&self) -> Result<(), u64> {
        invoke(103, 0, 0, 0).map(|_| ())
    }
    pub fn wait(&self, deadline_ns: u64) -> Result<u64, u64> {
        invoke(104, deadline_ns, 0, 0)
    }
    /// Deassert the device source first. A stale event cannot rearm the line.
    pub fn ack(&self, event: u64) -> Result<(), u64> {
        invoke(105, event, 0, 0).map(|_| ())
    }
}
pub struct DmaBuffer {
    base: *mut u8,
    len: usize,
}
impl DmaBuffer {
    pub fn alloc(pages: usize) -> Result<Self, u64> {
        invoke(106, pages as u64, 0, 0).map(|a| Self {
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
        invoke(107, offset as u64, len as u64, 0).map(|n| n as usize)
    }
    pub fn free(self) -> Result<(), u64> {
        invoke(108, 0, 0, 0).map(|_| ())
    }
}
