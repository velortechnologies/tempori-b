//! Bounded, linker-owned identity RAM. No firmware or DT memory guessing.
use core::{
    alloc::Layout,
    cell::UnsafeCell,
    ptr,
    sync::atomic::{
        AtomicU64,
        Ordering::{Acquire, Relaxed, Release},
    },
};
pub const PAGE: usize = 4096;
const LINE: usize = 64;
const FRAMES: usize = 64;
const CPUS: usize = crate::topology::MAX_CPUS;

fn mask(n: usize) -> u64 {
    u64::MAX >> (64 - n)
}
fn fit(bits: u64, n: usize, step: usize) -> Option<usize> {
    if n == 0 || n > 64 {
        return None;
    }
    (0..=64 - n)
        .step_by(step)
        .find(|&i| bits & (mask(n) << i) == 0)
}
#[repr(C, align(4096))]
struct Arena<const BYTES: usize> {
    data: UnsafeCell<[u8; BYTES]>,
    used: AtomicU64,
}
// SAFETY: the atomic ownership bitmap grants disjoint regions; publication on
// release pairs with acquire on reuse. No references span adjacent objects.
unsafe impl<const B: usize> Sync for Arena<B> {}
impl<const B: usize> Arena<B> {
    const fn new() -> Self {
        Self {
            data: UnsafeCell::new([0; B]),
            used: AtomicU64::new(0),
        }
    }
    fn base(&self) -> *mut u8 {
        self.data.get().cast()
    }
    fn owns(&self, p: *mut u8) -> bool {
        (p as usize).wrapping_sub(self.base() as usize) < B
    }
    fn claim(&self, n: usize, step: usize) -> Option<*mut u8> {
        let mut old = self.used.load(Relaxed);
        loop {
            let at = fit(old, n, step)?;
            match self
                .used
                .compare_exchange_weak(old, old | (mask(n) << at), Acquire, Relaxed)
            {
                Ok(_) => return Some(self.base().wrapping_add(at * (B / 64))),
                Err(v) => old = v,
            }
        }
    }
    unsafe fn release(&self, p: *mut u8, n: usize) {
        let start = (p as usize - self.base() as usize) / (B / 64);
        self.used.fetch_and(!(mask(n) << start), Release);
    }
    fn count(&self) -> usize {
        self.used.load(Acquire).count_ones() as usize
    }
}
pub struct Memory {
    pages: Arena<{ FRAMES * PAGE }>,
    cache: [Arena<PAGE>; CPUS],
    rt: [Arena<PAGE>; CPUS],
}
impl Memory {
    pub const fn new() -> Self {
        Self {
            pages: Arena::new(),
            cache: [const { Arena::new() }; CPUS],
            rt: [const { Arena::new() }; CPUS],
        }
    }
    pub fn used_pages(&self) -> usize {
        self.pages.count()
    }
    pub fn cached_live(&self) -> usize {
        self.cache.iter().map(Arena::count).sum()
    }
    /// Caller must return the original layout and pointer to free().
    pub fn alloc(&self, cpu: usize, l: Layout) -> *mut u8 {
        if l.size() == 0 || l.align() > PAGE {
            return ptr::null_mut();
        }
        if l.size() <= 1024
            && let Some(cache) = self.cache.get(cpu)
            && let Some(p) = cache.claim(l.size().div_ceil(LINE), l.align().div_ceil(LINE))
        {
            return p;
        }
        self.pages
            .claim(l.size().div_ceil(PAGE), 1)
            .unwrap_or(ptr::null_mut())
    }
    /// # Safety
    /// Exactly one free with the original layout, after the last access.
    pub unsafe fn free(&self, p: *mut u8, l: Layout) {
        for c in &self.cache {
            if c.owns(p) {
                unsafe { c.release(p, l.size().div_ceil(LINE)) };
                return;
            }
        }
        unsafe { self.pages.release(p, l.size().div_ceil(PAGE)) }
    }
    pub fn frame(&self) -> Option<Frame<'_>> {
        let p = self.pages.claim(1, 1)?;
        unsafe { p.write_bytes(0, PAGE) };
        Some(Frame { mem: self, p })
    }
    /// Explicit CPU/slot; one atomic reservation, no search, fallback or wait.
    pub fn rt_slot(&self, cpu: usize, index: usize) -> Option<RtSlot<'_>> {
        let a = self.rt.get(cpu)?;
        let bit = 1u64.checked_shl(u32::try_from(index).ok()?)?;
        if a.used.fetch_or(bit, Acquire) & bit != 0 {
            return None;
        }
        let p = a.base().wrapping_add(index * LINE);
        unsafe { p.write_bytes(0, LINE) };
        Some(RtSlot { arena: a, p })
    }
}
pub struct Frame<'a> {
    mem: &'a Memory,
    p: *mut u8,
}
impl Frame<'_> {
    pub fn address(&self) -> *mut u8 {
        self.p
    }
}
impl Drop for Frame<'_> {
    fn drop(&mut self) {
        unsafe { self.mem.pages.release(self.p, 1) }
    }
}
pub struct RtSlot<'a> {
    arena: &'a Arena<PAGE>,
    p: *mut u8,
}
impl RtSlot<'_> {
    pub fn bytes(&mut self) -> &mut [u8; LINE] {
        unsafe { &mut *self.p.cast() }
    }
}
impl Drop for RtSlot<'_> {
    fn drop(&mut self) {
        unsafe { self.arena.release(self.p, 1) }
    }
}

/// Allocation lengths live in EL1, never in the caller's writable page.
pub struct UserMap {
    bits: u64,
    sizes: [u16; 64],
}
impl UserMap {
    pub const fn new() -> Self {
        Self {
            bits: 0,
            sizes: [0; 64],
        }
    }
    pub fn reserve(&mut self, size: usize, align: usize) -> Option<usize> {
        if size == 0 || size > PAGE || !align.is_power_of_two() || align > PAGE {
            return None;
        }
        let n = size.div_ceil(LINE);
        let at = fit(self.bits, n, align.div_ceil(LINE))?;
        self.bits |= mask(n) << at;
        self.sizes[at] = size as u16;
        Some(at * LINE)
    }
    pub fn release(&mut self, off: usize) -> bool {
        if off >= PAGE || off % LINE != 0 {
            return false;
        }
        let at = off / LINE;
        let size = core::mem::take(&mut self.sizes[at]) as usize;
        if size == 0 {
            return false;
        }
        self.bits &= !(mask(size.div_ceil(LINE)) << at);
        true
    }
    pub fn contains(&self, off: usize, len: usize) -> bool {
        if off >= PAGE || len > PAGE - off {
            return false;
        }
        (0..=off / LINE)
            .rev()
            .find(|&i| self.sizes[i] != 0)
            .is_some_and(|i| off + len <= i * LINE + self.sizes[i] as usize)
    }
    pub fn free_bytes(&self) -> usize {
        self.bits.count_zeros() as usize * LINE
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frame_exhaustion_and_scrub() {
        static M: Memory = Memory::new();
        let mut held = Vec::new();
        for i in 0..64 {
            let f = M.frame().unwrap();
            assert_eq!(f.address() as usize % PAGE, 0);
            unsafe { f.address().write_bytes((i + 1) as u8, PAGE) }
            held.push(f);
        }
        assert!(M.frame().is_none());
        for i in (0..64).rev().step_by(2) {
            held.remove(i);
        }
        assert_eq!(M.used_pages(), 32);
        let two = Layout::from_size_align(PAGE * 2, PAGE).unwrap();
        assert!(M.alloc(0, two).is_null());
        let rt = M.rt_slot(1, 63).unwrap();
        assert!(M.rt_slot(1, 63).is_none());
        drop(rt);
        drop(held);
        let f = M.frame().unwrap();
        assert!(
            unsafe { core::slice::from_raw_parts(f.address(), PAGE) }
                .iter()
                .all(|&b| b == 0)
        );
        drop(f);
        let all = Layout::from_size_align(64 * PAGE, 4096).unwrap();
        let p = M.alloc(1, all);
        assert!(!p.is_null());
        assert!(M.frame().is_none());
        assert!(M.rt_slot(1, 63).is_some());
        unsafe { M.free(p, all) }
        assert_eq!(M.used_pages(), 0);
    }
    #[test]
    fn alignment_fallback_and_foreign_free() {
        static M: Memory = Memory::new();
        for e in 0..=12 {
            let l = Layout::from_size_align(65, 1 << e).unwrap();
            let p = M.alloc(0, l);
            assert!(!p.is_null());
            assert_eq!(p as usize % l.align(), 0);
            unsafe { M.free(p, l) }
        }
        let l = Layout::from_size_align(1024, 64).unwrap();
        let v: Vec<usize> = (0..5).map(|_| M.alloc(0, l) as usize).collect();
        assert_eq!((M.cached_live(), M.used_pages()), (64, 1));
        std::thread::spawn(move || {
            for p in v {
                unsafe { M.free(p as *mut u8, l) }
            }
        })
        .join()
        .unwrap();
        assert_eq!((M.cached_live(), M.used_pages()), (0, 0));
        assert!(
            M.alloc(1, Layout::from_size_align(8, 8192).unwrap())
                .is_null()
        );
    }
    #[test]
    fn user_bounds_and_fragmentation() {
        let mut m = UserMap::new();
        assert!(
            m.reserve(0, 1).is_none() && m.reserve(8, 3).is_none() && m.reserve(4097, 1).is_none()
        );
        assert_eq!(m.reserve(65, 16), Some(0));
        assert!(!m.release(64) && !m.release(1));
        assert!(m.contains(60, 5) && !m.contains(60, 6) && !m.contains(1, usize::MAX));
        assert!(m.release(0) && !m.release(0));
        for i in 0..64 {
            assert_eq!(m.reserve(64, 1), Some(i * 64));
        }
        for i in (0..64).step_by(2) {
            assert!(m.release(i * 64));
        }
        assert_eq!(m.free_bytes(), 2048);
        assert!(m.reserve(128, 1).is_none());
        for i in (1..64).step_by(2) {
            assert!(m.release(i * 64));
        }
        assert_eq!(m.reserve(PAGE, PAGE), Some(0));
        assert!(m.release(0));
    }
    #[test]
    fn concurrent_arenas() {
        static M: Memory = Memory::new();
        std::thread::scope(|s| {
            for id in 0..8 {
                s.spawn(move || {
                    for k in 0..3000 {
                        let l = Layout::from_size_align([64, 768, 4096, 8192][k % 4], 64).unwrap();
                        let p = M.alloc(id % 2, l);
                        assert!(!p.is_null());
                        unsafe {
                            p.write_bytes(id as u8, l.size());
                            if k % 32 == 0 {
                                std::thread::yield_now();
                            }
                            assert!(
                                core::slice::from_raw_parts(p, l.size())
                                    .iter()
                                    .all(|&x| x == id as u8)
                            );
                            M.free(p, l);
                        }
                    }
                });
            }
        });
        assert_eq!((M.cached_live(), M.used_pages()), (0, 0));
    }
}
