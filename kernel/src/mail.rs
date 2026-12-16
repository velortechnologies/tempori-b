//! One inline packet per ordered CPU pair. No dynamic allocation.
//! A failed claim never waits for a remote PE or overwrites its packet.
use crate::ipc::IpcError;
use core::{
    cell::UnsafeCell,
    sync::atomic::{
        AtomicU8,
        Ordering::{Acquire, Relaxed, Release},
    },
};
const FREE: u8 = 0;
const CLAIMED: u8 = 1;
const READY: u8 = 2;
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packet {
    pub len: u16,
    pub data: [u8; 256],
}
impl Packet {
    pub const EMPTY: Self = Self {
        len: 0,
        data: [0; 256],
    };
}
#[repr(align(64))]
pub struct Slot {
    state: AtomicU8,
    packet: UnsafeCell<Packet>,
}
// SAFETY: only the successful CAS owner can access packet; release/acquire
// orders both publication and reuse. No reference escapes a claim.
unsafe impl Sync for Slot {}
impl Slot {
    pub const fn empty() -> Self {
        Self {
            state: AtomicU8::new(FREE),
            packet: UnsafeCell::new(Packet::EMPTY),
        }
    }
    pub fn send(&self, p: &Packet) -> Result<(), IpcError> {
        if usize::from(p.len) > p.data.len() {
            return Err(IpcError::PayloadTooLarge);
        }
        self.state
            .compare_exchange(FREE, CLAIMED, Acquire, Relaxed)
            .map_err(|_| IpcError::SlotBusy)?;
        unsafe {
            self.packet.get().write(*p);
        }
        self.state.store(READY, Release);
        Ok(())
    }
    pub fn recv(&self) -> Result<Packet, IpcError> {
        self.recv_if(|_| true)
    }
    // A failed size or destination check must not consume the message.
    pub fn recv_if(&self, accept: impl FnOnce(&Packet) -> bool) -> Result<Packet, IpcError> {
        self.state
            .compare_exchange(READY, CLAIMED, Acquire, Relaxed)
            .map_err(|_| IpcError::Empty)?;
        let p = unsafe { self.packet.get().read() };
        if !accept(&p) {
            self.state.store(READY, Release);
            return Err(IpcError::BadPointer);
        }
        self.state.store(FREE, Release);
        Ok(p)
    }
    pub fn ready(&self) -> bool {
        self.state.load(Acquire) == READY
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounds() {
        let s = Slot::empty();
        let mut p = Packet::EMPTY;
        assert_eq!(s.recv(), Err(IpcError::Empty));
        p.len = 257;
        assert_eq!(s.send(&p), Err(IpcError::PayloadTooLarge));
        p.len = 256;
        s.send(&p).unwrap();
        assert_eq!(s.send(&Packet::EMPTY), Err(IpcError::SlotBusy));
        assert_eq!(s.recv_if(|p| p.len < 256), Err(IpcError::BadPointer));
        assert_eq!(s.recv(), Ok(p));
        s.send(&Packet::EMPTY).unwrap();
        assert_eq!(s.recv(), Ok(Packet::EMPTY));
    }
    #[test]
    fn concurrent_reuse() {
        let slot = Slot::empty();
        std::thread::scope(|s| {
            s.spawn(|| {
                for i in 0..10000u32 {
                    let mut p = Packet {
                        len: 256,
                        data: [i as u8; 256],
                    };
                    p.data[..4].copy_from_slice(&i.to_le_bytes());
                    while slot.send(&p).is_err() {
                        std::thread::yield_now();
                    }
                }
            });
            for i in 0..10000u32 {
                let p = loop {
                    if let Ok(p) = slot.recv() {
                        break p;
                    }
                    std::thread::yield_now();
                };
                assert_eq!(p.data[..4], i.to_le_bytes());
                assert!(p.data[4..].iter().all(|&b| b == i as u8));
            }
        });
    }
}
