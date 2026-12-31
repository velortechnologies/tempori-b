//! Split-ring transport for the QEMU virt DMA broker. The driver owns the
//! available and used rings; only the kernel resolves offsets into bus addresses.
use super::Selector;
use super::{caps::invoke, shm::Handle};
use core::arch::asm;
pub const N: usize = 8;
pub struct Transport(());
impl Transport {
    pub fn bind(pool: Handle, rings: Handle) -> Result<Self, u64> {
        invoke(Selector::VIRTIO_BIND, pool.token(), rings.token(), 0).map(|_| Self(()))
    }
    pub fn read(&self, reg: u64) -> Result<u32, u64> {
        invoke(Selector::VIRTIO_READ, reg, 0, 0).map(|v| v as u32)
    }
    pub fn write(&self, reg: u64, v: u32) -> Result<(), u64> {
        invoke(Selector::VIRTIO_WRITE, reg, v as u64, 0).map(|_| ())
    }
    pub fn wait(&self, deadline: u64) -> Result<(), u64> {
        invoke(Selector::VIRTIO_WAIT, deadline, 0, 0).map(|_| ())
    }
    pub fn reset(self) -> Result<(), u64> {
        invoke(Selector::VIRTIO_RESET, 0, 0, 0).map(|_| ())
    }
    /// # Safety
    /// base is the live, zeroed private ring mapping passed to bind. Single
    /// issuer, one Queue per index. Never reuse after transport reset.
    pub unsafe fn queue(&self, q: u64, base: *mut u8) -> Result<Queue, u64> {
        invoke(Selector::VIRTIO_QUEUE, q, 0, 0)?;
        Ok(Queue {
            base: unsafe { base.add(q as usize * 4096) },
            q,
            posted: 0,
            seen: 0,
            inflight: 0,
        })
    }
}
pub struct Queue {
    base: *mut u8,
    q: u64,
    posted: u16,
    seen: u16,
    inflight: u16,
}
impl Queue {
    /// The caller transfers the matching DMA slot until completion.
    pub fn put(&mut self, id: usize, len: usize) -> Result<(), u64> {
        if id >= N || self.inflight & (1 << id) != 0 {
            return Err(3);
        }
        invoke(Selector::VIRTIO_DESCRIPTOR, self.q, id as u64, len as u64)?;
        unsafe {
            self.base
                .add(4 + 2 * (self.posted as usize % N))
                .cast::<u16>()
                .write_volatile(id as u16);
            asm!("dmb oshst", options(nostack));
            self.posted = self.posted.wrapping_add(1);
            self.inflight |= 1 << id;
            self.base.add(2).cast::<u16>().write_volatile(self.posted);
        }
        Ok(())
    }
    pub fn kick(&self) -> Result<(), u64> {
        unsafe { asm!("dmb oshst", options(nostack)) }
        invoke(Selector::VIRTIO_WRITE, 0x50, self.q, 0).map(|_| ())
    }
    pub fn pop(&mut self) -> Result<Option<(usize, usize)>, u64> {
        unsafe {
            let used = self.base.add(2048);
            let n = used
                .add(2)
                .cast::<u16>()
                .read_volatile()
                .wrapping_sub(self.seen);
            if n == 0 {
                return Ok(None);
            }
            if n as usize > N {
                return Err(5);
            }
            asm!("dmb oshld", options(nostack));
            let e = used.add(4 + 8 * (self.seen as usize % N)).cast::<u32>();
            let id = e.read_volatile() as usize;
            let len = e.add(1).read_volatile() as usize;
            if id >= N || self.inflight & (1 << id) == 0 || len > 2048 {
                return Err(5);
            }
            self.inflight &= !(1 << id);
            self.seen = self.seen.wrapping_add(1);
            Ok(Some((id, len)))
        }
    }
}
