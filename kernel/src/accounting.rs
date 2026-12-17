//! Single masked writer per record. Readers never spin indefinitely.
//! Payload is atomic even during unsuccessful samples (no Rust data race).
use core::sync::atomic::{AtomicU64 as A, Ordering::*, fence};
pub struct Record<const N: usize> {
    seq: A,
    data: [A; N],
}
impl<const N: usize> Record<N> {
    pub const fn zero() -> Self {
        Self {
            seq: A::new(0),
            data: [const { A::new(0) }; N],
        }
    }
    // Caller owns this record. No competing or nested writers.
    pub fn edit(&self, f: impl FnOnce(&mut [u64; N])) {
        let s = self.seq.load(Relaxed);
        let mut row = core::array::from_fn(|i| self.data[i].load(Relaxed));
        f(&mut row);
        self.seq.store(s.wrapping_add(1), Relaxed);
        fence(Release);
        for (v, x) in self.data.iter().zip(row) {
            v.store(x, Relaxed)
        }
        self.seq.store(s.wrapping_add(2), Release);
    }
    pub fn read(&self, clock: impl Fn() -> u64) -> Option<([u64; N], u64)> {
        for _ in 0..8 {
            let s = self.seq.load(Acquire);
            if s & 1 != 0 {
                core::hint::spin_loop();
                continue;
            }
            let row = core::array::from_fn(|i| self.data[i].load(Relaxed));
            let now = clock();
            fence(Acquire);
            if self.seq.load(Relaxed) == s {
                return Some((row, now));
            }
        }
        None
    }
}
pub type Cpu = Record<9>;
pub type Task = Record<8>;
pub type Irq = Record<3>;
pub fn irq(v: &mut [u64; 3], ticks: u64) {
    v[0] = v[0].wrapping_add(1);
    v[1] = v[1].wrapping_add(ticks);
    v[2] = v[2].max(ticks);
}
fn charge(v: &mut [u64; 9], now: u64) {
    if v[8] != 0 {
        let i = (v[8] - 1) as usize;
        v[i] = v[i].wrapping_add(now.wrapping_sub(v[7]));
    }
    v[7] = now;
}
pub fn cpu(
    v: &mut [u64; 9],
    now: u64,
    idle: bool,
    switched: bool,
    preempt: bool,
    ready: u64,
    blocked: u64,
) {
    charge(v, now);
    v[2] = v[2].wrapping_add(switched as u64);
    v[3] = v[3].wrapping_add(preempt as u64);
    v[4] = ready;
    v[5] = blocked;
    v[6] = v[6].max(ready);
    v[8] = 1 + idle as u64;
}
pub fn cpu_sample(mut v: [u64; 9], now: u64) -> [u64; 8] {
    charge(&mut v, now);
    v[..8].try_into().unwrap()
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    Off = 0,
    Running = 1,
    Ready = 2,
}
fn accrue(v: &mut [u64; 8], now: u64) {
    if v[7] != 0 {
        let i = (v[7] - 1) as usize;
        v[i] = v[i].wrapping_add(now.wrapping_sub(v[6]));
    }
    v[6] = now;
}
pub fn task(v: &mut [u64; 8], now: u64, state: State, preempt: bool, boost: bool) {
    accrue(v, now);
    if state == State::Running && v[7] != 1 {
        v[2] = v[2].wrapping_add(1)
    }
    v[3] = v[3].wrapping_add(preempt as u64);
    v[5] = v[5].wrapping_add(boost as u64);
    v[7] = state as u64;
}
pub fn task_sample(mut v: [u64; 8], now: u64) -> [u64; 8] {
    accrue(&mut v, now);
    v
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn charge_open_intervals_once() {
        let mut c = [0; 9];
        cpu(&mut c, 10, true, false, false, 0, 1);
        cpu(&mut c, 20, false, true, false, 2, 0);
        assert_eq!(cpu_sample(c, 23), [3, 10, 1, 0, 2, 0, 2, 23]);
        cpu(&mut c, 25, false, true, true, 2, 1);
        cpu(&mut c, 27, true, true, false, 0, 3);
        assert_eq!(cpu_sample(c, 30), [7, 13, 3, 1, 0, 3, 2, 30]);
    }
    #[test]
    fn task_wait_boost_and_sleep() {
        use State::*;
        let mut t = [0; 8];
        for (n, s, p, b) in [
            (1, Ready, false, false),
            (4, Running, false, true),
            (6, Running, false, false),
            (9, Ready, true, false),
            (11, Running, false, false),
            (12, Off, false, false),
        ] {
            task(&mut t, n, s, p, b)
        }
        assert_eq!(task_sample(t, 100), [6, 5, 2, 1, 0, 1, 100, 0]);
    }
    #[test]
    fn wrap_and_irq_max() {
        let mut t = [0; 8];
        task(&mut t, u64::MAX - 1, State::Running, false, false);
        assert_eq!(task_sample(t, 3)[0], 5);
        let mut i = [0; 3];
        for ticks in [7, 1, 9, 2] {
            irq(&mut i, ticks)
        }
        assert_eq!(i, [4, 19, 9]);
    }
    #[test]
    fn odd_writer_returns_busy() {
        let r = Irq::zero();
        r.seq.store(1, Release);
        assert_eq!(r.read(|| 0), None)
    }
    #[test]
    fn no_torn_irq_rows() {
        let r = Irq::zero();
        std::thread::scope(|s| {
            s.spawn(|| {
                for _ in 0..50000 {
                    r.edit(|v| irq(v, 7))
                }
            });
            for _ in 0..50000 {
                if let Some(([n, sum, max], _)) = r.read(|| 0) {
                    assert_eq!(sum, n * 7);
                    assert_eq!(max, if n == 0 { 0 } else { 7 })
                }
            }
        });
        assert_eq!(r.read(|| 0).unwrap().0, [50000, 350000, 7]);
    }
}
