#![no_std]
//! Bare ELF side only. ABI v1: two contiguous pages, SPSC commands (0),
//! events (1), image (2) and mailbox (3). No scheduler or allocation.
mod pages;
#[path = "../../abi/syscalls.rs"]
mod sysno;
use core::sync::atomic::{AtomicU64 as A, Ordering::*};
use pages::Pages;
pub const ABI_VERSION: u32 = 1;
pub const REGION_BYTES: usize = 8192;
pub struct Bare(Pages);
impl Bare {
    /// # Safety
    /// Only once from the bare ELF with its original readable two-word startup block.
    /// Word 1 must point to an aligned, live 8192-byte RW region for the lifetime
    /// of this handle. Access it only via the v1 atomic channel protocol.
    pub unsafe fn from_start(args: *const u64) -> Self {
        Self(Pages(unsafe { args.add(1).read_unaligned() } as *mut A))
    }
    pub fn announce(&mut self, name: &str, version: u32) -> Result<(), u64> {
        if name.is_empty()
            || name.len() > 24
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
            || self.0.at(0).load(Acquire) != 0
        {
            return Err(3);
        }
        let mut buf = [0; 24];
        buf[..name.len()].copy_from_slice(name.as_bytes());
        for (i, w) in buf.chunks_exact(8).enumerate() {
            self.0
                .at(2 + i)
                .store(u64::from_le_bytes(w.try_into().unwrap()), Relaxed)
        }
        self.0.at(5).store(version as u64, Relaxed);
        self.0.at(0).store(name.len() as u64, Release);
        Ok(())
    }
    pub fn heartbeat(&mut self) {
        let h = self.0.at(1);
        h.store(h.load(Relaxed).wrapping_add(1), Release)
    }
    pub fn try_recv(&mut self, id: u8) -> Option<u64> {
        if id != 0 {
            return None;
        }
        self.0.pop(512)
    }
    pub fn try_send(&mut self, id: u8, v: u64) -> Result<(), u64> {
        if id != 1 {
            return Err(3);
        }
        self.0.push(576, v)
    }
    pub fn publish(&mut self, values: [u64; 8]) {
        let seq = self.0.at(640);
        let n = seq.load(SeqCst) & !1;
        seq.store(n.wrapping_add(1), SeqCst);
        for (i, v) in values.into_iter().enumerate() {
            self.0.at(641 + i).store(v, SeqCst)
        }
        seq.store(n.wrapping_add(2), SeqCst)
    }
    pub fn mailbox(&self) -> u64 {
        self.0.at(656).load(Acquire)
    }
}
impl Bare {
    /// Optional cooperative stop point. Quiesce hardware before exiting.
    pub fn stop_requested(&self) -> bool {
        self.0.at(6).load(Acquire) != 0
    }
}

#[cfg(all(target_arch = "aarch64", target_os = "none"))]
pub fn exit(code: u64) -> ! {
    unsafe {
        core::arch::asm!("svc #26","brk #0", in("x8")sysno::Selector::EXIT as u64,in("x0")code,options(noreturn))
    }
}
#[test]
#[cfg(test)]
fn abi() {
    let mut p = [const { A::new(0) }; REGION_BYTES / 8];
    let args = [3u64, p.as_mut_ptr() as u64];
    let mut b = unsafe { Bare::from_start(args.as_ptr()) };
    assert_eq!(b.announce("test", 1), Ok(()));
    assert!(b.announce("x", 2).is_err());
    b.heartbeat();
    assert_eq!(p[1].load(Acquire), 1);
    assert_eq!(b.try_send(0, 1), Err(3));
    assert_eq!(b.try_recv(1), None);
    for i in 0..32 {
        b.try_send(1, i).unwrap()
    }
    assert_eq!(b.try_send(1, 32), Err(2));
    assert_eq!(p[609].load(Acquire), 31);
    p[6].store(1, Release);
    assert!(b.stop_requested());
}
