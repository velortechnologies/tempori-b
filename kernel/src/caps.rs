//! Single boot-designated issuer, static task IDs. Each slot contains
//! generation:54 | destination:2 | delegates:4 | senders:4.
//! Handles carry generation and index only; knowing one confers no rights.
use crate::topology::JOBS;
use core::sync::atomic::{
    AtomicU64,
    Ordering::{AcqRel, Acquire, Release},
};
const _: () = assert!(JOBS == 4);
const STEP: u64 = 1024;
pub struct Table {
    root: AtomicU64,
    slots: [AtomicU64; 16],
}
impl Table {
    pub const fn empty() -> Self {
        Self {
            root: AtomicU64::new(u64::MAX),
            slots: [const { AtomicU64::new(0) }; 16],
        }
    }
    /// Called once before releasing jobs.
    pub fn bootstrap(&self, id: usize) {
        assert!(id < JOBS);
        assert_eq!(self.root.swap(id as u64, AcqRel), u64::MAX);
    }
    /// Pool only: caller serializes all operations through the lifecycle gate.
    /// Drop every handle touching the retiring slot (including copies).
    pub fn retire(&self, id: usize, all: bool) {
        assert!(id < JOBS);
        for slot in &self.slots {
            let w = slot.load(Acquire);
            if all || ((w >> 8) & 3) == id as u64 || w & (1 << id) != 0 {
                slot.store(w & !(STEP - 1), Release);
            }
        }
    }
    pub fn exit(&self, id: usize) {
        let _ = self
            .root
            .compare_exchange(id as u64, u64::MAX, Release, Acquire);
    }
    pub fn issue(&self, id: usize, owner: usize, to: usize, delegate: bool) -> Option<u64> {
        if id >= JOBS || owner >= JOBS || to >= JOBS || self.root.load(Acquire) != id as u64 {
            return None;
        }
        for (i, s) in self.slots.iter().enumerate() {
            let old = s.load(Acquire);
            if old % STEP != 0 {
                continue;
            }
            let Some(generation) = old.checked_add(STEP) else {
                continue;
            };
            let rights = if delegate { 17 } else { 1 };
            let new = generation | ((to as u64) << 8) | (rights << owner);
            if s.compare_exchange(old, new, AcqRel, Acquire).is_ok() {
                return Some((generation >> 6) | i as u64);
            }
        }
        None
    }
    fn live(&self, h: u64) -> Option<(&AtomicU64, u64)> {
        if h >> 58 != 0 || self.root.load(Acquire) == u64::MAX {
            return None;
        }
        let s = &self.slots[(h & 15) as usize];
        let w = s.load(Acquire);
        (w & 15 != 0 && w >> 10 == h >> 4).then_some((s, w))
    }
    pub fn target(&self, id: usize, h: u64) -> Option<usize> {
        let (_, w) = self.live(h)?;
        (id < JOBS && w & (1 << id) != 0).then_some(((w >> 8) & 3) as usize)
    }
    /// Add send only. A concurrent change can cause a retryable failure.
    pub fn copy_send(&self, id: usize, h: u64, recipient: usize) -> bool {
        let Some((s, w)) = self.live(h) else {
            return false;
        };
        id < JOBS
            && recipient < JOBS
            && w & (16 << id) != 0
            && s.compare_exchange(w, w | (1 << recipient), AcqRel, Acquire)
                .is_ok()
    }
    pub fn revoke(&self, id: usize, h: u64) -> bool {
        if id >= JOBS || self.root.load(Acquire) != id as u64 {
            return false;
        }
        let Some((s, w)) = self.live(h) else {
            return false;
        };
        // Sole issuer serializes issue/revoke. Concurrent copies cannot change generation.
        s.store(w & !(STEP - 1), Release);
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authority() {
        let t = Table::empty();
        assert_eq!(t.issue(0, 1, 2, true), None);
        t.bootstrap(0);
        assert_eq!(t.issue(1, 1, 2, true), None);
        let h = t.issue(0, 1, 2, true).unwrap();
        assert_eq!(t.target(3, h), None);
        assert_eq!(t.target(1, h | 1 << 63), None);
        assert!(!t.revoke(1, h));
        assert!(t.copy_send(1, h, 3));
        assert_eq!(t.target(3, h), Some(2));
        assert!(!t.copy_send(3, h, 0));
        assert!(t.revoke(0, h));
        assert!(!t.copy_send(1, h, 3));
        assert_eq!(t.target(3, h), None);
        let next = t.issue(0, 1, 2, false).unwrap();
        assert_ne!(h, next);
        assert!(!t.revoke(0, h));
        assert_eq!(t.target(1, h), None);
        assert!(!t.copy_send(1, next, 3));
        t.exit(0);
        assert_eq!(t.target(1, next), None);
    }
    #[test]
    fn retire_generation() {
        let t = Table::empty();
        t.bootstrap(0);
        let h = t.issue(0, 1, 2, true).unwrap();
        let k = t.issue(0, 0, 1, false).unwrap();
        assert!(t.copy_send(1, h, 3));
        t.retire(3, false);
        assert_eq!(t.target(1, h), None);
        assert_eq!(t.target(0, k), Some(1));
        t.retire(1, false);
        assert_eq!(t.target(0, k), None);
        let n = t.issue(0, 1, 2, true).unwrap();
        assert_ne!(h, n);
        t.retire(0, true);
        assert_eq!(t.target(1, n), None);
    }
    #[test]
    fn full() {
        let t = Table::empty();
        t.bootstrap(0);
        for _ in 0..16 {
            assert!(t.issue(0, 1, 2, false).is_some())
        }
        assert!(t.issue(0, 1, 2, false).is_none());
    }
}
