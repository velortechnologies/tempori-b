//! Fixed boot ABI: 0 commands, 1 events, 2 process image, 3 mailbox.
#[cfg(not(test))]
use super::caps::invoke;
use core::sync::atomic::{AtomicU64 as A, Ordering::*};
struct Pages(*mut A);
pub struct Bare(Pages);
pub struct Client(Pages);
impl Pages {
    fn at(&self, k: usize) -> &A {
        unsafe { &*self.0.add(k) }
    }
    fn push(&self, q: usize, v: u64) -> Result<(), u64> {
        let w = self.at(q).load(Relaxed);
        if w.wrapping_sub(self.at(q + 1).load(Acquire)) >= 32 {
            return Err(2);
        }
        self.at(q + 2 + (w as usize % 32)).store(v, Relaxed);
        self.at(q).store(w.wrapping_add(1), Release);
        Ok(())
    }
    fn pop(&self, q: usize) -> Option<u64> {
        let r = self.at(q + 1).load(Relaxed);
        if !(1..=32).contains(&self.at(q).load(Acquire).wrapping_sub(r)) {
            return None;
        }
        let v = self.at(q + 2 + (r as usize % 32)).load(Relaxed);
        self.at(q + 1).store(r.wrapping_add(1), Release);
        Some(v)
    }
}
impl Bare {
    /// # Safety
    /// Only once from the bare ELF with its original startup block.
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
#[cfg(not(test))]
pub fn grant(cpu: u64, pid: u64) -> Result<(), u64> {
    invoke(116, cpu, pid, 0).map(|_| ())
}
impl Client {
    #[cfg(not(test))]
    pub fn attach(cpu: u64) -> Result<Self, u64> {
        invoke(117, cpu, 0, 0).map(|v| Self(Pages(v as *mut A)))
    }
    pub fn try_send(&mut self, id: u8, v: u64) -> Result<(), u64> {
        if id != 0 {
            return Err(3);
        }
        self.0.push(512, v)
    }
    pub fn try_recv(&mut self, id: u8) -> Option<u64> {
        if id != 1 {
            return None;
        }
        self.0.pop(576)
    }
    pub fn heartbeat(&self) -> u64 {
        self.0.at(1).load(Acquire)
    }
    pub fn set_mailbox(&mut self, v: u64) {
        self.0.at(656).store(v, Release)
    }
    pub fn snapshot(&self) -> Option<[u64; 8]> {
        let seq = self.0.at(640);
        let n = seq.load(SeqCst);
        if n == 0 || n & 1 != 0 {
            return None;
        }
        let data = core::array::from_fn(|i| self.0.at(641 + i).load(SeqCst));
        (seq.load(SeqCst) == n).then_some(data)
    }
}
#[cfg(test)]
#[test]
fn roundtrip() {
    let mut p = [const { A::new(0) }; 1024];
    let mut b = Bare(Pages(p.as_mut_ptr()));
    let mut c = Client(Pages(p.as_mut_ptr()));
    assert_eq!(b.announce("bad/name", 1), Err(3));
    b.announce("motor-control", 1).unwrap();
    assert!(c.snapshot().is_none());
    b.publish([7; 8]);
    assert_eq!(c.snapshot(), Some([7; 8]));
    p[640].store(3, SeqCst);
    assert!(c.snapshot().is_none());
    for k in [512, 513] {
        p[k].store(u64::MAX - 4, Relaxed)
    }
    for i in 0..32 {
        c.try_send(0, i).unwrap()
    }
    assert_eq!(c.try_send(0, 0), Err(2));
    for i in 0..32 {
        assert_eq!(b.try_recv(0), Some(i))
    }
    assert_eq!(b.try_recv(0), None);
}

/// Synchronous shell ABI. Only the trusted barectl ELF holds this right.
#[cfg(not(test))]
pub fn control(cpu: u64, op: u64, path: &[u8]) -> i64 {
    super::call(123, cpu, op, path.as_ptr() as u64, path.len() as u64, 0)
}
impl Bare {
    /// Optional cooperative stop point. Quiesce hardware before exiting.
    pub fn stop_requested(&self) -> bool {
        self.0.at(6).load(Acquire) != 0
    }
}
