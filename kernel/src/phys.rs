//! Bitmap of 4 KiB frames for the contiguous virt bank. Bit 1 is unavailable.
pub const BASE: usize = if cfg!(any(board = "rpi4", board = "rpi_zero2w")) {
    0
} else {
    0x4000_0000
};
pub const PAGE: usize = 4096;
pub const MAX: usize = (3usize << 30) / PAGE;
pub struct Pages {
    bits: [u64; MAX / 64],
    count: usize,
    free: usize,
    upper: usize,
}
impl Pages {
    pub const fn new() -> Self {
        Self {
            bits: [0; MAX / 64],
            count: 0,
            free: 0,
            upper: 0,
        }
    }
    pub fn init(&mut self, bytes: usize) {
        assert!(bytes > 0 && bytes % PAGE == 0 && bytes / PAGE <= MAX && self.count == 0);
        self.count = bytes / PAGE;
        self.free = self.count;
        self.upper = self.count;
    }
    pub fn available(&self) -> usize {
        self.free
    }
    fn mark(&mut self, mut a: usize, b: usize, taken: bool) {
        while a < b {
            let end = b.min((a / 64 + 1) * 64);
            let mask = (u64::MAX >> (64 - (end - a))) << (a % 64);
            let w = &mut self.bits[a / 64];
            if taken {
                self.free -= (!*w & mask).count_ones() as usize;
                *w |= mask;
            } else {
                self.free += (*w & mask).count_ones() as usize;
                *w &= !mask;
            }
            a = end;
        }
    }
    pub fn reserve(&mut self, a: u64, b: u64) {
        if b <= a {
            return;
        }
        let first = (a as usize).saturating_sub(BASE) / PAGE;
        let end = (b as usize)
            .saturating_sub(BASE)
            .div_ceil(PAGE)
            .min(self.count);
        self.mark(first, end, true);
    }
    pub fn take(&mut self, n: usize) -> Option<usize> {
        if n == 0 || n > self.free {
            return None;
        }
        let mut end = self.upper;
        let mut i = end;
        while i > 0 {
            let word = self.bits[(i - 1) / 64];
            let within = (i - 1) % 64 + 1;
            let aligned = word << (64 - within);
            if aligned >> 63 != 0 {
                i -= within.min(aligned.leading_ones() as usize);
                end = i;
            } else {
                i -= within.min(aligned.leading_zeros() as usize);
                if end - i >= n {
                    let start = end - n;
                    self.mark(start, end, true);
                    if n == 1 || end == self.upper {
                        self.upper = start;
                    }
                    return Some(BASE + start * PAGE);
                }
            }
        }
        None
    }
    /// Only the frame owner may return an original run.
    pub fn give(&mut self, addr: usize, n: usize) {
        let first = (addr - BASE) / PAGE;
        self.mark(first, first + n, false);
        self.upper = self.upper.max(first + n);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_bank_and_holes() {
        let mut p = Pages::new();
        p.init(MAX * PAGE);
        p.reserve(BASE.saturating_sub(50) as u64, (BASE + 1) as u64);
        p.reserve((BASE + 63 * PAGE + 1) as u64, (BASE + 65 * PAGE) as u64);
        p.reserve((BASE + 64 * PAGE) as u64, (BASE + 65 * PAGE) as u64);
        assert_eq!(p.available(), MAX - 3);
        assert_eq!(p.take(MAX - 65), Some(BASE + 65 * PAGE));
        assert_eq!(p.take(63), None);
        assert_eq!(p.take(62), Some(BASE + PAGE));
        assert_eq!(p.take(1), None);
        p.give(BASE + PAGE, 62);
        p.give(BASE + 65 * PAGE, MAX - 65);
        assert_eq!(p.take(1), Some(BASE + (MAX - 1) * PAGE));
    }
    #[test]
    fn fragmented_odd_bank() {
        let mut p = Pages::new();
        p.init(131 * PAGE);
        p.reserve(0, BASE as u64);
        p.reserve(u64::MAX - 1, u64::MAX);
        let mut v = Vec::new();
        while let Some(a) = p.take(1) {
            v.push(a)
        }
        assert_eq!(v.len(), 131);
        for &a in v.iter().step_by(2) {
            p.give(a, 1)
        }
        assert_eq!(p.take(2), None);
        for &a in v.iter().skip(1).step_by(2) {
            p.give(a, 1)
        }
        assert_eq!(p.take(131), Some(BASE));
    }
}
