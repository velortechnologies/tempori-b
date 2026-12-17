//! Two SPSC queues in control page zero. Each descriptor transfers ownership
//! of the named slot; no cross-process pointers. First 12 bytes are headroom.
use core::sync::atomic::{AtomicU64, Ordering::*};
const N: usize = 8;
pub const HEAD: usize = 12;
pub const MAX: usize = 1514;
pub struct Link(*mut u8);
impl Link {
    /// # Safety
    /// Live RW mapping of nine shared pages; exactly one producer/consumer
    /// for each direction. Stop all access before the owner tears it down.
    pub unsafe fn new(base: *mut u8) -> Self {
        Self(base)
    }
    fn word(&self, tx: bool, k: usize) -> &AtomicU64 {
        unsafe { &*self.0.cast::<AtomicU64>().add(32 * tx as usize + k) }
    }
    pub fn push(&self, tx: bool, id: usize, len: usize) -> Result<(), u64> {
        if id >= N || len > MAX {
            return Err(3);
        }
        let w = self.word(tx, 0).load(Relaxed);
        if w.wrapping_sub(self.word(tx, 1).load(Acquire)) >= N as u64 {
            return Err(2);
        }
        self.word(tx, 2 + w as usize % N)
            .store(((len as u64) << 8) | id as u64, Relaxed);
        self.word(tx, 0).store(w.wrapping_add(1), Release);
        Ok(())
    }
    pub fn pop(&self, tx: bool) -> Result<(usize, usize), u64> {
        let r = self.word(tx, 1).load(Relaxed);
        let count = self.word(tx, 0).load(Acquire).wrapping_sub(r);
        if count == 0 {
            return Err(2);
        }
        if count > N as u64 {
            return Err(3);
        }
        let x = self.word(tx, 2 + r as usize % N).load(Relaxed);
        let (id, len) = ((x & 255) as usize, (x >> 8) as usize);
        if id >= N || len > MAX {
            return Err(3);
        }
        self.word(tx, 1).store(r.wrapping_add(1), Release);
        Ok((id, len))
    }
    pub fn slot(&self, tx: bool, id: usize) -> *mut u8 {
        assert!(id < N);
        self.0.wrapping_add(4096 + (tx as usize * N + id) * 2048)
    }
}
#[test]
fn wrap_and_full() {
    let mut m = [0u64; 512];
    let link = unsafe { Link::new(m.as_mut_ptr().cast()) };
    for k in 0..2 {
        link.word(false, k).store(u64::MAX - 3, Relaxed)
    }
    for i in 0..N {
        link.push(false, i, 42).unwrap()
    }
    assert_eq!(link.push(false, 0, 42), Err(2));
    for i in 0..N {
        assert_eq!(link.pop(false), Ok((i, 42)))
    }
    assert_eq!(link.pop(false), Err(2));
    assert_eq!(link.push(true, 8, 42), Err(3));
    assert_eq!(link.push(true, 0, MAX + 1), Err(3));
}
