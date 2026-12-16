//! Static EL0 jobs: directed grants and a single atomic wait-for graph.
use crate::topology::JOBS;
use core::sync::atomic::{AtomicU64, Ordering::SeqCst};
const _: () = assert!(JOBS == 4);
pub const TIMEOUT: u64 = 6;
pub const CANCELLED: u64 = 7;
pub const DENIED: u64 = 8;
pub const DEADLOCK: u64 = 9;
pub const NOT_WAITING: u64 = 10;
const STOP: u64 = 15;

#[derive(Clone, Copy, Debug, Default)]
pub struct Policy {
    pub send: u64,
    pub cancel: u64,
    pub observe: u64,
    pub priorities: u64,
}
pub fn bit(src: usize, dst: usize) -> u64 {
    1 << (src * JOBS + dst)
}
impl Policy {
    pub fn parse(args: &[u8], count: usize) -> Result<Self, &'static str> {
        let mut p = Self::default();
        for token in args.split(|b| b.is_ascii_whitespace() || *b == 0) {
            let mut field = token.splitn(2, |&b| b == b'=');
            let name = field.next().unwrap();
            let mask = match name {
                b"grant" => &mut p.send,
                b"cancel" => &mut p.cancel,
                b"observe" => &mut p.observe,
                b"prio" => &mut p.priorities,
                _ => continue,
            };
            let Some([a @ b'0'..=b'9', b':', b @ b'0'..=b'9']) = field.next() else {
                return Err("bad job policy");
            };
            let (i, j) = ((a - b'0') as usize, (b - b'0') as usize);
            if i >= count {
                return Err("unknown job");
            }
            if name == b"prio" {
                if j == 0 || *mask & (15 << (4 * i)) != 0 {
                    return Err("invalid or duplicate priority");
                }
                *mask |= (j as u64) << (4 * i);
            } else {
                if j >= count || i == j {
                    return Err("bad grant");
                }
                *mask |= bit(i, j);
            }
        }
        Ok(p)
    }
}
fn edge(g: u64, i: usize) -> u64 {
    (g >> (4 * i)) & 15
}
fn set(g: u64, i: usize, v: u64) -> u64 {
    (g & !(15 << (4 * i))) | (v << (4 * i))
}
pub struct Graph(AtomicU64);
impl Graph {
    pub const fn new() -> Self {
        Self(AtomicU64::new(0))
    }
    // High bit distinguishes join from receive. A queued packet satisfies
    // receive only; it cannot resolve a dependency on task termination.
    #[cfg(test)]
    fn begin(&self, i: usize, peer: usize) -> Result<(), u64> {
        self.link(i, peer, false, |_, _, _| false)
    }
    // A generation above the edge bits protects a ready check against ABA.
    pub fn link(
        &self,
        i: usize,
        peer: usize,
        join: bool,
        ready: impl Fn(usize, usize, bool) -> bool,
    ) -> Result<(), u64> {
        let mut cycle = false;
        self.0
            .fetch_update(SeqCst, SeqCst, |mut g| {
                cycle = false;
                if edge(g, i) != 0 {
                    return None;
                }
                let mut n = peer;
                for _ in 0..JOBS {
                    if n == i {
                        // Validate even a negative decision: the other job may
                        // have left its wait and consumed the packet while we
                        // were checking readiness. A no-op CAS retries on change.
                        cycle = true;
                        return Some(g);
                    }
                    let v = edge(g, n);
                    if v == 0 || v == STOP {
                        break;
                    }
                    let next = (v & 7) as usize - 1;
                    if ready(n, next, v & 8 != 0) {
                        g = set(g, n, 0);
                        break;
                    }
                    n = next;
                }
                Some(set(g, i, peer as u64 + 1 + if join { 8 } else { 0 }).wrapping_add(1 << 16))
            })
            .map_err(|_| DEADLOCK)
            .and_then(|_| if cycle { Err(DEADLOCK) } else { Ok(()) })
    }
    pub fn cancel(&self, i: usize) -> bool {
        self.0
            .fetch_update(SeqCst, SeqCst, |g| match edge(g, i) {
                0 | STOP => None,
                _ => Some(set(g, i, STOP)),
            })
            .is_ok()
    }
    pub fn cancelled(&self, i: usize) -> bool {
        edge(self.0.load(SeqCst), i) == STOP
    }
    pub fn finish(&self, i: usize) -> bool {
        edge(self.0.fetch_and(!(15 << (4 * i)), SeqCst), i) == STOP
    }
    pub fn effective(&self, base: u64) -> [u8; JOBS] {
        let g = self.0.load(SeqCst);
        let mut p = core::array::from_fn(|i| edge(base, i) as u8);
        for _ in 1..JOBS {
            for i in 0..JOBS {
                let to = edge(g, i);
                if to != 0 && to != STOP {
                    let j = (to & 7) as usize - 1;
                    p[j] = p[j].max(p[i]);
                }
            }
        }
        p
    }
}
#[test]
fn donation_chain_and_withdrawal() {
    let g = Graph::new();
    g.begin(3, 2).unwrap();
    g.begin(2, 1).unwrap();
    g.begin(1, 0).unwrap();
    assert_eq!(g.effective(0x9321), [9; 4]);
    assert_eq!(g.begin(0, 3), Err(DEADLOCK));
    assert!(g.cancel(2));
    assert!(!g.cancel(2));
    assert_eq!(g.effective(0x9321), [2, 2, 9, 9]);
    assert!(g.finish(2));
    assert!(!g.finish(3));
    assert!(!g.cancel(3));
    assert_eq!(g.effective(0x9321), [2, 2, 3, 9]);
}
#[test]
fn directed_grants() {
    let p = Policy::parse(b"grant=0:1 cancel=1:0 observe=2:1 prio=2:7", 3).unwrap();
    assert_eq!(p.send, bit(0, 1));
    assert_eq!(p.cancel, bit(1, 0));
    assert_eq!(p.observe, bit(2, 1));
    assert_eq!(p.priorities, 0x700);
    for s in [
        "grant=1:1",
        "cancel=1:4",
        "observe=1:2",
        "prio=0:2 prio=0:4",
        "grant=0:10",
        "prio=9:9",
    ] {
        assert!(Policy::parse(s.as_bytes(), 2).is_err());
    }
}
#[test]
fn packet_unblocks_receive_not_join() {
    let g = Graph::new();
    g.begin(0, 1).unwrap();
    g.link(1, 0, false, |_, _, join| !join).unwrap();
    assert!(!g.cancel(0));
    g.finish(1);
    g.link(0, 1, true, |_, _, _| false).unwrap();
    assert_eq!(g.link(1, 0, false, |_, _, join| !join), Err(DEADLOCK));
}
#[test]
fn race_cancel_finish() {
    use std::sync::Barrier;
    let g = Graph::new();
    let barrier = Barrier::new(2);
    let won = AtomicU64::new(0);
    std::thread::scope(|s| {
        s.spawn(|| {
            for _ in 0..2000 {
                barrier.wait();
                won.store(g.cancel(0) as u64, SeqCst);
                barrier.wait();
            }
        });
        for _ in 0..2000 {
            g.begin(0, 1).unwrap();
            barrier.wait();
            let stopped = g.finish(0);
            barrier.wait();
            assert_eq!(won.load(SeqCst), stopped as u64);
            assert!(!g.cancelled(0));
        }
    })
}

#[test]
fn retry_cycle_if_the_other_wait_finished_during_ready_check() {
    let g = Graph::new();
    g.begin(0, 1).unwrap();
    let result = g.link(1, 0, false, |_, _, _| {
        g.finish(0);
        false
    });
    assert_eq!(result, Ok(()));
    assert!(!g.finish(1));
}
