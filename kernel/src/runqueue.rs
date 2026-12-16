//! Per-PE ready queues: bitmap selection, FIFO order, stable EDF insertion.
//! Fixed priorities outrank lower priorities; earlier deadlines break ties
//! within a priority, then FIFO/RR order. No allocation in the IRQ path.
pub const N: usize = 16;
pub const IDLE: usize = N;
pub const FIFO: u8 = 0;
pub const RR: u8 = 1;
pub const EDF: u8 = 2;
pub struct Ready {
    bitmap: u32,
    head: [usize; 32],
    next: [usize; N],
    level: [u8; N],
    due: [u64; N],
}
impl Ready {
    pub const fn new() -> Self {
        Self {
            bitmap: 0,
            head: [IDLE; 32],
            next: [IDLE; N],
            level: [255; N],
            due: [u64::MAX; N],
        }
    }
    pub fn first(&self) -> usize {
        if self.bitmap == 0 {
            IDLE
        } else {
            self.head[31 - self.bitmap.leading_zeros() as usize]
        }
    }
    pub fn contested(&self, id: usize) -> bool {
        id < N && self.first() == id && self.next[id] < N && self.due[self.next[id]] == self.due[id]
    }
    pub fn remove(&mut self, id: usize) {
        let p = self.level[id] as usize;
        if p == 255 {
            return;
        }
        let mut link = &mut self.head[p];
        let tail = self.next[id];
        while *link != id {
            link = &mut self.next[*link];
        }
        *link = tail;
        if self.head[p] == IDLE {
            self.bitmap &= !(1 << p)
        }
        self.level[id] = 255;
    }
    pub fn put(&mut self, id: usize, p: u8, due: u64) {
        if self.level[id] == p && self.due[id] == due {
            return;
        }
        self.remove(id);
        let mut prev = IDLE;
        let mut at = self.head[p as usize];
        while at != IDLE && self.due[at] <= due {
            prev = at;
            at = self.next[at]
        }
        self.next[id] = at;
        if prev == IDLE {
            self.head[p as usize] = id
        } else {
            self.next[prev] = id
        }
        self.due[id] = due;
        self.level[id] = p;
        self.bitmap |= 1 << p;
    }
    pub fn rotate(&mut self, id: usize) {
        if id < N && self.level[id] != 255 {
            let p = self.level[id];
            self.remove(id);
            self.put(id, p, self.due[id])
        }
    }
}
impl Default for Ready {
    fn default() -> Self {
        Self::new()
    }
}

// Bounded transitive priority inheritance. A dependency names a full PID;
// a stale edge must not boost a new claimant of the same directory index.
pub fn inherit(mut pri: [u8; N], pid: [u64; N], wait: [u64; N]) -> [u8; N] {
    for _ in 0..N {
        let mut changed = false;
        for i in 0..N {
            let j = wait[i] as usize & (N - 1);
            if pid[i] != u64::MAX && wait[i] != u64::MAX && wait[i] == pid[j] && pri[j] < pri[i] {
                pri[j] = pri[i];
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    pri
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn highest_fifo_rr() {
        let mut q = Ready::new();
        assert_eq!(q.first(), IDLE);
        for id in (0..N).rev() {
            q.put(id, 0, u64::MAX)
        }
        assert_eq!(q.first(), 15);
        assert!(q.contested(15));
        q.put(1, 31, u64::MAX);
        assert_eq!(q.first(), 1);
        q.remove(1);
        q.rotate(15);
        assert_eq!(q.first(), 14);
        for i in 0..N {
            q.remove(i)
        }
        assert_eq!(q.first(), IDLE);
    }
    #[test]
    fn deadline_stable() {
        let mut q = Ready::new();
        for (i, d) in [70, 40, 40, 50].into_iter().enumerate() {
            q.put(i, 3, d)
        }
        for i in [1, 2, 3, 0] {
            assert_eq!(q.first(), i);
            q.remove(i)
        }
    }
    #[test]
    fn inherited_chain() {
        let mut p = [0; N];
        p[3] = 30;
        let mut ids = [u64::MAX; N];
        ids[1..4].copy_from_slice(&[17, 18, 19]);
        let mut edges = [u64::MAX; N];
        edges[3] = 18;
        edges[2] = 17;
        assert_eq!(inherit(p, ids, edges)[1], 30);
        ids[2] = 34;
        edges[2] = u64::MAX;
        assert_eq!(inherit(p, ids, edges), p);
    }
}
