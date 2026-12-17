use core::sync::atomic::{AtomicU64 as A, Ordering::*};
pub(crate) struct Pages(pub(crate) *mut A);

impl Pages {
    pub(crate) fn at(&self, k: usize) -> &A {
        unsafe { &*self.0.add(k) }
    }
    pub(crate) fn push(&self, q: usize, v: u64) -> Result<(), u64> {
        let w = self.at(q).load(Relaxed);
        if w.wrapping_sub(self.at(q + 1).load(Acquire)) >= 32 {
            return Err(2);
        }
        self.at(q + 2 + (w as usize % 32)).store(v, Relaxed);
        self.at(q).store(w.wrapping_add(1), Release);
        Ok(())
    }
    pub(crate) fn pop(&self, q: usize) -> Option<u64> {
        let r = self.at(q + 1).load(Relaxed);
        if !(1..=32).contains(&self.at(q).load(Acquire).wrapping_sub(r)) {
            return None;
        }
        let v = self.at(q + 2 + (r as usize % 32)).load(Relaxed);
        self.at(q + 1).store(r.wrapping_add(1), Release);
        Some(v)
    }
}
