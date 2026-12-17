//! Test the daemon on actual encoded datagrams. No device I/O.
#![allow(dead_code)]
extern crate std;
use super::{coe, cycle, ec_frame as frame, ethercat::*};
use std::{cell::RefCell, vec, vec::Vec};
#[path = "../../tempori-tgz/src/lib.rs"]
mod fixed;
mod phy {
    pub const MAC: [u8; 6] = [2; 6];
}
mod tempori {
    pub fn write(_: &[u8]) {}
}
fn recv(_: u64, _: u64) -> Result<u64, u64> {
    Err(1)
}
fn send(_: u64, _: u64) -> Result<(), u64> {
    Err(1)
}
std::thread_local!(static BUS:RefCell<Bus>=RefCell::new(Bus::default()));
fn with<T>(f: impl FnOnce(&mut Bus) -> T) -> T {
    BUS.with(|b| f(&mut b.borrow_mut()))
}
fn now() -> u64 {
    with(|b| b.time)
}
fn sleep_until(t: u64) {
    with(|b| b.time = b.time.max(t))
}
#[derive(Default)]
struct Bus {
    time: u64,
    nodes: Vec<Vec<u8>>,
    reply: Vec<u8>,
    wc: i16,
    bad_lrw: Option<u32>,
    lrw_trace: Vec<(u32, usize)>,
    stale: bool,
    drop: bool,
    objects: Vec<u8>,
    offset: usize,
    toggle: bool,
    mbx: u8,
    abort: bool,
    corrupt: bool,
    tgzd: bool,
    native_status: [u32; 2],
    op_seen: bool,
    frozen: bool,
    bench_first: bool,
    not_ready_ticks: usize,
    controls: Vec<u16>,
    bench_origin: i32,
    targets: Vec<i32>,
    qualified: bool,
}
fn identity(i: usize) -> Expected {
    Expected {
        identity: [100, 200, 300, i as u32 + 1],
        inputs: 4,
        outputs: if i == 0 { 2 } else { 0 },
        lrw: true,
    }
}
fn setup(n: usize) -> (Master, Chain, [u8; CONFIG]) {
    let mut cfg = [0; CONFIG];
    cfg[..4].copy_from_slice(&2_000_000u32.to_le_bytes());
    cfg[4] = n as u8;
    with(|b| {
        *b = Bus::default();
        for i in 0..n {
            let mut r = vec![0; 65536];
            r[4] = 2;
            r[5] = 4;
            r[8] = 12;
            r[0x130] = 2;
            r[0x440] = 1;
            r[0x400..0x402].copy_from_slice(&2498u16.to_le_bytes());
            r[0x420..0x422].copy_from_slice(&100u16.to_le_bytes());
            r[0x111] = if i + 1 == n { 0x56 } else { 0x5a };
            r[0x904..0x908].copy_from_slice(&(((n - i - 1) * 200) as u32).to_le_bytes());
            r[0x918..0x920].copy_from_slice(&(500000u64 + i as u64 * 105).to_le_bytes());
            r[0x910..0x918].copy_from_slice(&1_000_000_000u64.to_le_bytes());
            r[0x800..0x810]
                .copy_from_slice(&[0, 16, 32, 0, 0x26, 0, 1, 0, 0, 17, 32, 0, 0x22, 0, 1, 0]);
            let e = identity(i);
            let a = 8 + i * RECORD;
            e.encode((&mut cfg[a..a + RECORD]).try_into().unwrap());
            b.nodes.push(r);
        }
    });
    (
        Master {
            idx: 0,
            ctr: [[0; 2]; 255],
            end: 2_000_000_000,
        },
        Chain::new(),
        cfg,
    )
}
impl Bus {
    fn mail(&mut self, i: usize) {
        let node = &mut self.nodes[i];
        let mut b = [0; 32];
        let q = &node[0x1000..0x1020];
        self.mbx = self.mbx % 7 + 1;
        b[5] = 3 | self.mbx << 4;
        b[7] = 0x30;
        b[0] = 10;
        b[9..12].copy_from_slice(&q[9..12]);
        let idx = u(&q[9..]);
        let sub = q[11];
        let e = if self.tgzd { bench_identity() } else { identity(i) };
        match q[8] {
            0x40 if self.abort => {
                b[8] = 0x80;
                b[12..16].copy_from_slice(&0x06020000u32.to_le_bytes())
            }
            0x40 if self.tgzd && idx == 0x1008 && sub == 0 && self.objects.len() == 4 => {
                b[8] = 0x43;
                b[12..16].copy_from_slice(&self.objects);
            }
            0x40 if idx == 0x3000 || (self.tgzd && idx == 0x1008 && sub == 0) => {
                b[8] = 0x41;
                b[12..16].copy_from_slice(&(self.objects.len() as u32).to_le_bytes());
                self.offset = self.objects.len().min(16);
                b[0] += self.offset as u8;
                b[16..16 + self.offset].copy_from_slice(&self.objects[..self.offset]);
            }
            0x40 => {
                let value: u32 = match (idx, sub) {
                    (0x2303, 0) if self.tgzd => 3,
                    (0x6060 | 0x6061, 0) if self.tgzd => 8,
                    (0x2010, 0) if self.tgzd => 2000,
                    (0x60c2, 1) if self.tgzd => 200,
                    (0x60c2, 2) if self.tgzd => 251,
                    (0x6064, 0) if self.tgzd => self.bench_origin as u32,
                    (0x3325, 0) if self.tgzd => self.native_status[0],
                    (0x3425, 0) if self.tgzd => self.native_status[1],
                    (0x1c12, 0) => (e.outputs != 0) as u32,
                    (0x1c13, 0) => 1,
                    (0x1c12, 1) if self.tgzd => 0x1701,
                    (0x1c13, 1) if self.tgzd => 0x1b01,
                    (0x1c12, 1) => 0x1600,
                    (0x1c13, 1) => 0x1a00,
                    (0x1600 | 0x1a00, 0) => 1,
                    (0x1600, 1) => 16,
                    (0x1a00, 1) => 32,
                    _ => panic!(),
                };
                b[8] = 0x43;
                b[12..16].copy_from_slice(&value.to_le_bytes());
            }
            0x21 => {
                self.objects = q[16..6 + u(q) as usize].to_vec();
                b[8] = 0x60;
            }
            0x60 | 0x70 => {
                let n = (self.objects.len() - self.offset).min(23);
                let last = n + self.offset == self.objects.len();
                b[8] = (q[8] & 16) | last as u8 | ((7usize.saturating_sub(n) as u8) << 1);
                b[0] = (3 + n).max(10) as u8;
                b[9..9 + n].copy_from_slice(&self.objects[self.offset..self.offset + n]);
                self.offset += n;
                if self.toggle {
                    b[8] ^= 16
                }
            }
            c if c < 32 => {
                self.objects
                    .extend_from_slice(&q[9..6 + u(q) as usize - ((c >> 1) & 7) as usize]);
                b[8] = 0x20 | c & 16;
            }
            _ => panic!(),
        }
        node[0x1100..0x1120].copy_from_slice(&b);
        node[0x80d] |= 8;
    }
    fn process(&mut self, frame: &[u8]) {
        self.reply.clear();
        self.reply.extend_from_slice(frame);
        let f = &mut self.reply;
        let cmd = f[16];
        let i = u(&f[18..]).wrapping_neg() as usize;
        let r = u(&f[20..]) as usize;
        let n = u(&f[22..]) as usize;
        let address = u32::from_le_bytes(f[18..22].try_into().unwrap());
        let d = &mut f[26..26 + n];
        let mut wc = 0u16;
        match cmd {
            13 => {
                assert_eq!(r, 0x910);
                wc = self.nodes.len() as u16
            }
            7 | 8 => {
                for node in &mut self.nodes {
                    if cmd == 8 && r != 0x900 {
                        assert_eq!(r, 0x120);
                        node[0x130] = d[0]
                    }
                    wc += 1
                }
            }
            1 | 2 if i < self.nodes.len() => {
                let node = &mut self.nodes[i];
                wc = 1;
                if cmd == 1 {
                    d.copy_from_slice(&node[r..r + n]);
                    if r == 0x1100 {
                        node[0x80d] = 0
                    }
                    if self.corrupt && r == 0x600 {
                        d[0] ^= 1
                    }
                } else {
                    node[r..r + n].copy_from_slice(d);
                    match r {
                        0x120 => {
                            self.op_seen |= d[0] == 8;
                            node[0x130] = d[0]
                        }
                        0x502 => {
                            let e = if self.tgzd {
                                bench_identity()
                            } else {
                                identity(i)
                            };
                            let val = match u(&d[2..]) {
                                a @ (8 | 10 | 12 | 14) => {
                                    e.identity[((a - 8) / 2) as usize].to_le_bytes()
                                }
                                0x18 => [0, 16, 32, 0],
                                0x1a => [0, 17, 32, 0],
                                0x1c => [4, 0, 0, 0],
                                0x40 => [41, 0, 16, 0],
                                0x4a => [0, 18, 0, 0],
                                0x4c => [0x64, 0, 1, 3],
                                0x4e => [0, 19, 0, 0],
                                0x50 => [0x20, 0, 1, 4],
                                _ => panic!(),
                            };
                            node[0x502..0x504].fill(0);
                            node[0x508..0x50c].copy_from_slice(&val);
                        }
                        0x1000 => self.mail(i),
                        _ => {}
                    }
                }
            }
            1 | 2 => {}
            10..=12 => {
                for (j, node) in self.nodes.iter_mut().enumerate() {
                    for slot in [0x600, 0x610] {
                        let m = &node[slot..slot + 16];
                        if m[12] == 0 {
                            continue;
                        }
                        let addr = u32::from_le_bytes(m[..4].try_into().unwrap());
                        if addr < address || addr >= address + n as u32 {
                            continue;
                        }
                        let a = (addr - address) as usize;
                        let len = u(&m[4..]) as usize;
                        if m[11] == 1 {
                            assert_eq!(u(&m[8..]), 0x1300);
                            assert_ne!(cmd, 11);
                            if self.tgzd {
                                d[a..a + len].copy_from_slice(&node[0x1300..0x1300 + len]);
                            } else {
                                d[a..a + len].fill((j + 1) as u8);
                            }
                            wc += 1
                        } else {
                            assert_eq!(u(&m[8..]), 0x1200);
                            assert_ne!(cmd, 10);
                            node[0x1200..0x1200 + len].copy_from_slice(&d[a..a + len]);
                            if self.bench_first {
                                self.bench_first = false;
                                assert_eq!(node[0x1200..0x1228], fixed::bench::hold(self.bench_origin));
                            }
                            // Synthetic servo consumes only the mapped wire bytes.
                            if self.tgzd && node[0x130] == 8 {
                                self.targets.push(i32::from_le_bytes(node[0x1200..0x1204].try_into().unwrap()));
                                let cw = u(&node[0x120c..]);
                                self.controls.push(cw);
                                node[0x130c] = match (node[0x130c], cw) {
                                    (0, 0) if self.not_ready_ticks > 0 => {
                                        self.not_ready_ticks -= 1;
                                        0
                                    }
                                    (_, 0) => 64,
                                    (64 | 33, 6) => 33,
                                    (33 | 35, 7) => 35,
                                    (35 | 39, 15) => 39,
                                    _ => 8,
                                };
                                if node[0x130c] == 39 && !self.frozen {
                                    node.copy_within(0x1200..0x1204, 0x1300);
                                }
                            }
                            wc += if cmd == 12 { 2 } else { 1 }
                        }
                    }
                }
                if cmd == 12 && self.tgzd {
                    self.lrw_trace.push((address, n));
                    if self.bad_lrw == Some(address) {
                        wc = 2;
                    }
                }
                wc = wc.wrapping_add_signed(self.wc)
            }
            _ => panic!(),
        }
        self.reply[26 + n..28 + n].copy_from_slice(&wc.to_le_bytes());
        if self.stale {
            self.reply[17] ^= 1
        }
    }
}
mod genet {
    use super::*;
    pub fn send(b: &[u8]) -> R<()> {
        with(|s| s.process(b));
        Ok(())
    }
    pub fn receive(b: &mut [u8]) -> R<usize> {
        with(|s| {
            s.time += 1000;
            if s.drop {
                s.time += 3_000_000;
                return Err(6);
            }
            let n = s.reply.len();
            b[..n].copy_from_slice(&s.reply);
            Ok(n)
        })
    }
}
fn approved_simulation(_config: &[u8]) -> bool {
    with(|s| s.qualified)
}
include!("master.rs");
#[test]
fn simulated_start() {
    let (mut m, mut c, mut cfg) = setup(3);
    m.chain_call(&mut c, CHAIN_START, &mut cfg).unwrap();
    assert_eq!(c.measured, [5, 0]);
    assert_eq!(c.seq, 1);
    assert_eq!(&c.image[..14], &[0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3]);
    m.chain_shutdown(&mut c, 0).unwrap();
    assert!(c.safe)
}
#[test]
fn chain_shm_and_exclusivity() {
    let (mut m, mut c, cfg) = setup(3);
    let mut page = [0; 4096];
    page[..CONFIG].copy_from_slice(&cfg);
    let mut legacy = cycle::Cycle::default();
    let mut call = |op: u8, n: usize, b: &mut [u8; 4096]| {
        m.call(
            b.as_mut_ptr(),
            op as u64 | (n as u64) << 40,
            &mut legacy,
            &mut c,
        )
    };
    assert_eq!(call(CHAIN_START, CONFIG, &mut page), Ok(1));
    assert_eq!(call(BEGIN, 1, &mut page), Err(2));
    assert_eq!(call(CHAIN_GET, HEADER + IMAGE, &mut page), Ok(1));
    let s = ChainStatus::decode(page[2048..2048 + HEADER].try_into().unwrap());
    assert!(s.active);
    assert_eq!(
        (s.outputs, s.inputs, s.measured, s.expected),
        (2, 12, [5, 0], [5, 0])
    );
    assert_eq!(page[2048 + HEADER + 2], 1);
    page[0] = 1;
    assert_eq!(call(CHAIN_PUT, 2, &mut page), Err(8));
    page[..2].fill(0);
    assert_eq!(call(CHAIN_PUT, 2, &mut page), Ok(1));
    assert_eq!(call(CHAIN_STOP, 1, &mut page), Ok(1));
    assert_eq!(call(CHAIN_GET, HEADER + IMAGE, &mut page), Err(17));
    assert_eq!(call(CHAIN_GET, 2049, &mut page), Err(8));
}
#[test]
fn segmented() {
    for len in [5, 15, 16, 17, 22, 23, 24, 39, 40, 41, 255, 1024] {
        let (mut m, _, _) = setup(1);
        let mut data = [0; SDO_LIMIT];
        for (i, v) in data.iter_mut().enumerate() {
            *v = i as u8
        }
        m.long_sdo(0, 0x300000, true, &mut data[..len]).unwrap();
        with(|s| assert_eq!(s.objects, &data[..len]));
        let mut dest = [0; SDO_LIMIT + 2];
        m.long_sdo(0, 0x300000, false, &mut dest).unwrap();
        assert_eq!(u(&dest) as usize, len);
        assert_eq!(dest[2..2 + len], data[..len]);
    }
}
#[test]
fn segmented_errors() {
    for err in [9, 12, 0x06020000] {
        let (mut m, _, _) = setup(1);
        with(|s| {
            s.toggle = err == 9;
            s.abort = err > 12;
            s.objects = vec![5; if err == 12 { 1025 } else { 61 }]
        });
        assert_eq!(
            m.long_sdo(0, 0x300000, false, &mut [0; SDO_LIMIT + 2]),
            Err(err)
        );
    }
}
#[test]
fn preflight() {
    for err in [20, 21, 22, 23, 25, 26] {
        let (mut m, mut c, mut cfg) = setup(3);
        match err {
            20 => cfg[4] = 2,
            21 => cfg[8 + 2 * RECORD] ^= 1,
            22 => with(|b| b.nodes[2][4] = 0),
            23 => cfg[8 + 16] = 5,
            25 => with(|b| b.corrupt = true),
            _ => {
                cfg[5] = 1;
                with(|b| b.nodes[1][0x92c..0x930].copy_from_slice(&1001u32.to_le_bytes()))
            }
        }
        assert_eq!(m.chain_call(&mut c, CHAIN_START, &mut cfg), Err(err));
        assert!(!c.active);
        with(|s| {
            assert!(
                s.nodes
                    .iter()
                    .all(|r| r[0x130] == if err < 23 { 2 } else { 1 })
            )
        })
    }
}
#[test]
fn faults() {
    for case in 0..9 {
        let (mut m, mut c, mut cfg) = setup(3);
        cfg[5] = 1;
        m.chain_call(&mut c, CHAIN_START, &mut cfg).unwrap();
        sleep_until(c.next);
        let expected = with(|s| match case {
            0 => {
                s.wc = 1;
                5
            }
            1 => {
                s.wc = -1;
                5
            }
            2 => {
                s.nodes.pop();
                20
            }
            3 => {
                s.nodes[1][0x130] = 0x14;
                19
            }
            4 => {
                s.stale = true;
                6
            }
            5 => {
                s.time = c.expires;
                17
            }
            6 => {
                s.time += c.period;
                27
            }
            7 => {
                s.nodes[1][0x92d] = 6;
                26
            }
            _ => {
                s.drop = true;
                6
            }
        });
        let e = m.chain_tick(&mut c).unwrap_err();
        assert_eq!(e, expected);
        let stopped = m.chain_shutdown(&mut c, e);
        assert_eq!(stopped.is_ok(), !matches!(case, 2 | 4 | 8));
        assert!(!c.active);
        assert_eq!(c.seq, 1);
        assert_eq!(c.error, e);
        assert_eq!(c.image, [0; IMAGE]);
        assert_eq!(
            m.chain_call(&mut c, CHAIN_GET, &mut [0; HEADER + IMAGE]),
            Err(17)
        );
    }
}
#[test]
fn synthetic_op() {
    let (mut m, mut c, mut cfg) = setup(2);
    with(|s| s.qualified = true);
    m.chain_call(&mut c, CHAIN_START, &mut cfg).unwrap();
    assert!(c.operational);
    with(|s| assert!(s.nodes.iter().all(|n| n[0x130] == 8)));
    m.chain_call(&mut c, CHAIN_PUT, &mut [7, 11]).unwrap();
    sleep_until(c.next);
    m.chain_tick(&mut c).unwrap();
    with(|s| {
        assert_eq!(s.nodes[0][0x1200..0x1202], [7, 11]);
        s.nodes[0][0x440] = 0
    });
    sleep_until(c.next);
    assert_eq!(m.chain_tick(&mut c), Err(28));
    m.chain_shutdown(&mut c, 28).unwrap();
    assert!(c.safe)
}
#[test]
fn soak() {
    for split in [true, false] {
        let (mut m, mut c, mut cfg) = setup(NODES);
        if split {
            cfg[8 + 20] = 0
        }
        m.chain_call(&mut c, CHAIN_START, &mut cfg).unwrap();
        for i in 1..=50_000 {
            if i % 10 == 0 {
                m.chain_call(&mut c, CHAIN_PUT, &mut [0; 2]).unwrap()
            }
            sleep_until(c.next);
            m.chain_tick(&mut c).unwrap();
            assert_eq!(c.measured, if split { [1, 16] } else { [18, 0] });
            assert_eq!(c.seq, i + 1);
            assert_eq!(c.image[65], 16);
        }
        m.chain_shutdown(&mut c, 0).unwrap();
    }
}
#[test]
fn dc_line() {
    let (mut m, mut c, mut cfg) = setup(3);
    cfg[5] = 1;
    m.chain_call(&mut c, CHAIN_START, &mut cfg).unwrap();
    with(|s| {
        for (i, node) in s.nodes.iter().enumerate() {
            assert_eq!(node[0x981], 3);
            assert_eq!(&node[0x928..0x92c], &(100 * i as u32).to_le_bytes());
            assert_eq!(&node[0x920..0x928], &(-5 * i as i64).to_le_bytes());
            assert_eq!(&node[0x990..0x998], &1_100_000_000u64.to_le_bytes())
        }
    });
    m.chain_shutdown(&mut c, 0).unwrap();
    with(|s| assert!(s.nodes.iter().all(|n| n[0x981] == 0)));
    let (mut m, mut c, mut cfg) = setup(3);
    cfg[5] = 1;
    with(|s| s.nodes[1][0x111] = 0x6a);
    assert_eq!(m.chain_call(&mut c, CHAIN_START, &mut cfg), Err(26));
    with(|s| assert!(s.nodes.iter().all(|n| n[0x130] == 2)));
}

#[test]
fn dc_port_status_polarity() {
    // Independent wire values, including the old inverted simulator patterns.
    for (count, port_byte) in [(1, 0x01), (2, 0x05), (1, 0x55), (1, 0x54),
                               (1, 0x59), (1, 0x5a), (2, 0x56), (2, 0x66)] {
        let (mut m, mut c, mut cfg) = setup(count);
        cfg[5] = 1;
        with(|s| s.nodes[0][0x111] = port_byte);
        assert_eq!(m.chain_call(&mut c, CHAIN_START, &mut cfg), Err(26));
        with(|s| assert!(s.nodes.iter().all(|n| n[0x130] == 2 && n[0x981] == 0)));
    }
    let (mut m, mut c, mut cfg) = setup(1);
    cfg[5] = 1;
    with(|s| s.nodes[0][0x110..0x112].copy_from_slice(&0x5611u16.to_le_bytes()));
    m.chain_call(&mut c, CHAIN_START, &mut cfg).unwrap();
    m.chain_shutdown(&mut c, 0).unwrap();
}

#[test]
fn no_watchdog_no_op() {
    let (mut m, mut c, mut cfg) = setup(2);
    with(|s| {
        s.qualified = true;
        s.nodes[0][0x420] = 0;
    });
    assert_eq!(m.chain_call(&mut c, CHAIN_START, &mut cfg), Err(28));
    assert!(!c.active && c.safe && !c.operational);
}

// Offline TGZD 1701/1b01 fixture. No control word, no device backend.
// Latch a bad sample until a new simulated session is constructed.
#[derive(Default)]
struct CspPreview {
    last: Option<i32>,
    next: u64,
    failed: bool,
}

impl CspPreview {
    fn timed_sample(
        &mut self,
        seq: u64,
        wkc: u16,
        input: &[u8],
        goal: i32,
        times: (u64, u64),
        period: u64,
    ) -> Option<[u8; 40]> {
        let (captured, now) = times;
        if !matches!(now.checked_sub(captured), Some(age) if age < period) {
            self.failed = true;
            return None;
        }
        self.sample(seq, wkc, input, goal)
    }

    fn sample(&mut self, seq: u64, wkc: u16, input: &[u8], goal: i32) -> Option<[u8; 40]> {
        if self.failed || seq != self.next || wkc != 1 {
            self.failed = true;
            return None;
        }
        self.failed = true;
        let axes = fixed::feedback(input)?;
        // Preview only: never assume an already enabled axis is a clean start.
        if self.last.is_none() && axes.iter().any(|a| a.status & 4 != 0) {
            return None;
        }
        let actual = axes[0].position;
        let target = match self.last {
            None => actual,
            Some(last) => {
                if last.abs_diff(actual) > 32 {
                    return None;
                }
                let delta = (i64::from(goal) - i64::from(last)).clamp(-8, 8);
                last.checked_add(delta as i32)?
            }
        };
        let out = fixed::csp_position_image(fixed::ID, fixed::CSP, [40; 2], target)?;
        self.next = seq.checked_add(1)?;
        self.last = Some(target);
        self.failed = false;
        Some(out)
    }
}

#[test]
fn tgzd_csp_simulated_round_trip() {
    // Synthetic feedback: one sample delay, ideal tracking, not a drive model.
    let mut input = [0; 40];
    input[..4].copy_from_slice(&[0xe0, 0xca, 0x0b, 0]);
    input[20..24].fill(0xff);
    let mut preview = CspPreview::default();
    let mut expected = 772832_i32;
    for seq in 0..=32 {
        let goal = if seq <= 16 { 772712 } else { 772832 };
        let image = preview.sample(seq, 1, &input, goal).unwrap();
        if seq != 0 {
            expected += (goal - expected).signum() * 8;
        }
        assert_eq!(&image[..4], &expected.to_le_bytes());
        assert_eq!(&image[4..], &[0; 36]);
        let mut frame_buf = [0; 1514];
        let n = frame::encode(&mut frame_buf, [2; 6], seq as u8, 2, 0x12000000, 40);
        frame_buf[26..66].copy_from_slice(&image);
        let mut reply = frame_buf;
        reply[66] = 1;
        assert_eq!(frame::response(&reply[..n], &frame_buf, 40), Some(1));
        input[..4].copy_from_slice(&reply[26..30]);
    }
    assert_eq!(expected, 772832);
}

#[test]
fn tgzd_csp_rejects_bad_samples() {
    for (seq, wc, len, pos) in [
        (0, 1, 40, 0_i32),
        (2, 1, 40, 0),
        (1, 0, 40, 0),
        (1, 2, 40, 0),
        (1, 1, 32, 0),
        (1, 1, 44, 0),
        (1, 1, 40, 33),
    ] {
        let mut s = CspPreview::default();
        let mut buf = [0; 44];
        s.sample(0, 1, &buf[..40], 1).unwrap();
        buf[..4].copy_from_slice(&pos.to_le_bytes());
        assert!(s.sample(seq, wc, &buf[..len], 1).is_none());
        assert!(s.sample(1, 1, &[0; 40], 1).is_none());
    }
}

#[test]
fn tgzd_csp_short_final_step() {
    let mut s = CspPreview::default();
    let mut input = [0; 40];
    for (seq, expected) in [0_i32, -8, -11, -11].into_iter().enumerate() {
        let out = s.sample(seq as u64, 1, &input, -11).unwrap();
        assert_eq!(&out[..4], &expected.to_le_bytes());
        input[..4].copy_from_slice(&out[..4]);
    }
}

#[test]
fn tgzd_csp_bench_start_and_sample_age() {
    let mut b = [0; 40];
    b[..4].copy_from_slice(&772832_i32.to_le_bytes());
    b[32..34].copy_from_slice(&0x0600_u16.to_le_bytes());
    for (sw, stamp) in [(0x1237_u16, 1000), (0x1240, 500), (0x1240, 1001)] {
        let mut s = CspPreview::default();
        b[12..14].copy_from_slice(&sw.to_le_bytes());
        assert!(
            s.timed_sample(0, 1, &b, 772712, (stamp, 1000), 500)
                .is_none()
        );
        b[12..14].copy_from_slice(&0x1240_u16.to_le_bytes());
        assert!(
            s.timed_sample(0, 1, &b, 772712, (1000, 1000), 500)
                .is_none()
        );
    }
    let mut s = CspPreview::default();
    let first = s.timed_sample(0, 1, &b, 772712, (999, 1000), 500).unwrap();
    assert_eq!(first[..4], b[..4]);
    assert!(s.timed_sample(1, 1, &b, 772712, (999, 1500), 500).is_none());
}

fn bench_identity() -> Expected {
    Expected {
        identity: [0x666, 9, 10, 0],
        inputs: 40,
        outputs: 40,
        lrw: true,
    }
}
#[test]
fn tgzd_chain_to_csp() {
    use fixed::motion::*;
    let (mut m, mut c, mut cfg) = setup(1);
    bench_identity().encode((&mut cfg[8..8 + RECORD]).try_into().unwrap());
    let pos = 772832i32;
    with(|s| {
        s.qualified = true;
        s.tgzd = true;
        s.nodes[0][0x1300..0x1304].copy_from_slice(&pos.to_le_bytes());
        s.nodes[0][0x130c] = 64;
    });
    m.chain_call(&mut c, CHAIN_START, &mut cfg).unwrap();
    let mut axis = Axis::new(
        fixed::ID,
        fixed::CSP,
        [40; 2],
        Limits {
            period_ns: c.period,
            step: 8,
            tracking: 32,
            travel: 256,
            transitions: 6,
        },
    )
    .unwrap();
    let mut page = [0; HEADER + IMAGE];
    for i in 1..=21 {
        m.chain_call(&mut c, CHAIN_GET, &mut page).unwrap();
        let s = ChainStatus::decode(page[..HEADER].try_into().unwrap());
        assert_eq!(s.seq, i);
        assert!(s.operational);
        let out = axis
            .update(
                Sample {
                    seq: i,
                    stamp: s.timestamp_ns,
                    now: now(),
                    wkc: s.measured,
                    input: &page[HEADER + 40..HEADER + 80],
                },
                772712,
                i >= 20,
            )
            .unwrap();
        assert_eq!(out[20..], [0; 20]);
        let mut b = [0; 56];
        b[..8].copy_from_slice(&s.seq.to_le_bytes());
        b[8..16].copy_from_slice(&s.timestamp_ns.to_le_bytes());
        b[16..].copy_from_slice(&out);
        m.chain_call(&mut c, CHAIN_PUT_FOR, &mut b).unwrap();
        let expiry = c.expires;
        assert_eq!(m.chain_call(&mut c, CHAIN_PUT_FOR, &mut b), Err(30));
        assert_eq!(m.chain_call(&mut c, CHAIN_PUT, &mut [0; 40]), Err(30));
        sleep_until(c.next);
        m.chain_tick(&mut c).unwrap();
        with(|s| assert_eq!(s.nodes[0][0x1200..0x1228], out));
        assert_eq!(m.chain_call(&mut c, CHAIN_PUT_FOR, &mut b), Err(30));
        assert_eq!(expiry, c.expires);
    }
    assert_eq!(
        i32::from_le_bytes(c.image[40..44].try_into().unwrap()),
        772712
    );
    assert_eq!(axis.phase(), fixed::cia402::Phase::Stopped);
    sleep_until(c.next);
    assert_eq!(m.chain_tick(&mut c), Err(30));
    m.chain_shutdown(&mut c, 30).unwrap();
    assert!(c.safe);
}

fn bench_bus(hw: bool) -> Master {
    let (m, _, _) = setup(1);
    with(|s| {
        s.tgzd = true;
        s.native_status = [if hw { 0xb2 } else { 0xb0 }, 0x90];
        s.objects = vec![0x54, 0x47, 0x5a, 0x44];
        s.bench_first = true;
        s.bench_origin = 772832;
        s.nodes[0][0x1300..0x1304].copy_from_slice(&772832i32.to_le_bytes());
        s.nodes[0][0x130c] = 64;
    });
    m
}
#[test]
fn bench_no_op() {
    let mut m = bench_bus(false);
    assert_eq!(m.bench(None, |_, _| true), Ok(772832));
    with(|s| {
        assert!(!s.op_seen);
        assert_eq!(s.nodes[0][0x130], 1)
    });
}
#[test]
fn bench_one_stroke() {
    let mut m = bench_bus(true);
    let p = limits::request(true).unwrap().unwrap();
    let mut n = 0;
    assert_eq!(
        m.bench(Some(p), |seq, _| {
            n += 1;
            seq == n
        }),
        Ok(787396)
    );
    with(|s| {
        assert!(s.op_seen);
        let mut last = 772832;
        let mut ticks = 0;
        for &target in &s.targets {
            if target == last {
                assert!(ticks == 0 || ticks == 1000);
                continue;
            }
            assert!(matches!(target - last, 14 | 15));
            ticks += 1;
            if ticks % 40 == 0 {
                let degrees = (target - 772832) as f64 * 360.0 / 1048576.0;
                assert!((degrees - (ticks / 40) as f64 * 0.2).abs() < 0.00035);
            }
            last = target;
        }
        assert_eq!((ticks, last), (1000, 787396));
        let r = &s.nodes[0];
        assert_eq!(r[0x130], 1);
        assert_eq!(u(&r[0x120c..]), 0);
        assert_eq!(u(&r[0x1210..]), 29491);
        assert_eq!(u(&r[0x1224..]), 32767);
        assert_eq!(r[0x130c], 64);
    });
}
#[test]
fn bench_refusals() {
    for case in 0..10 {
        let mut m = bench_bus(true);
        let p = fixed::bench::Profile::new(
            if case == 1 { 500000 } else { 2000000 },
            1,
        ).unwrap();
        with(|s| match case {
            0 => s.nodes[0][0x130] = 1,
            2 => s.nodes[0][0x440] = 0,
            3 => s.nodes[0][0x1300] = 0,
            4 => s.nodes[0][0x130c] = 39,
            5 => s.nodes[0][0x1320] = 39,
            6 => s.wc = 1,
            7 => s.frozen = true,
            _ => {}
        });
        let r = m.bench(Some(p), |seq, _| {
            !((case == 8 && seq == 10) || (case == 9 && with(|s| s.op_seen)))
        });
        assert!(r.is_err(), "case {case}");
        with(|s| {
            assert_eq!(s.op_seen, matches!(case, 3 | 7 | 9), "case {case}: {r:?}");
            assert_ne!(s.nodes[0][0x130], 8);
        });
    }
}
#[test]
fn bench_check_watchdog() {
    let mut m = bench_bus(false);
    with(|s| s.nodes[0][0x440] = 0);
    assert_eq!(m.bench(None, |_, _| true), Err(28));
    with(|s| {
        assert!(!s.op_seen);
        assert_eq!(s.nodes[0][0x130], 1);
    });
}
#[test]
fn bench_profile_rejects_missing_limits() {
    for (period, limit) in [(500000, 0), (500000, 11), (125000, 1)] {
        assert!(fixed::bench::Profile::new(period, limit).is_none());
    }
}
#[path = "../motor-demo/models.rs"]
mod models;
#[path = "../motor-demo/limits.rs"]
mod limits;

#[test]
fn bench_demo_ten_percent_only_at_2ms() {
    assert_eq!(limits::request(false), Ok(None));
    use fixed::bench::Profile;
    assert_eq!(limits::request(true).unwrap().unwrap(), Profile::demo_2ms(2_000_000, 100).unwrap());
    assert!(Profile::demo_2ms(2_000_000, 101).is_none());
    assert!(Profile::demo_2ms(2_000_000, 0).is_none());
    assert!(Profile::demo_2ms(500_000, 100).is_none());
    assert!(Profile::new(2_000_000, 100).is_none());
}

#[test]
fn bench_exact_family_only() {
    assert!(models::supported(b"TGZD"));
    assert!(models::supported(b"TGZD\0"));
    for name in [b"".as_slice(), b"TGZ", b"TGZS", b"TGZD2", b"TGZD\0X", b"TGZD-48-15-30-ETH"] {
        for permit in [None, fixed::bench::Profile::new(2000000, 1)] {
            let mut m = bench_bus(permit.is_some());
            with(|s| s.objects = name.to_vec());
            assert_eq!(m.bench(permit, |_, _| true), Err(33));
            with(|s| assert!(!s.op_seen));
        }
    }
}

#[test]
fn bench_check_accepts_hw_input_only() {
    let mut m = bench_bus(true);
    with(|s| s.native_status = [0xb2, 0x82]);
    assert_eq!(m.bench(None, |_, _| true), Ok(772832));
    with(|s| assert!(!s.op_seen));
    for status in [[0xb3, 0x82], [0xb6, 0x82], [0xb2, 0x83], [0xb2, 0x86]] {
        for permit in [None, limits::request(true).unwrap()] {
            let mut m = bench_bus(true);
            with(|s| s.native_status = status);
            assert_eq!(m.bench(permit, |_, _| true), Err(18));
            with(|s| assert!(!s.op_seen));
        }
    }
    let mut m = bench_bus(false);
    assert_eq!(m.bench(limits::request(true).unwrap(), |_, _| true), Err(18));
    with(|s| assert!(!s.op_seen));
}

#[test]
fn bench_zero_position_is_data_not_readiness() {
    for (origin, actual, status, expected) in [
        (0, 0i32, 0x40, Ok(0)),
        (0, 0, 0, Err(34)),
        (772832, 772832, 0, Err(34)),
        (0, 10, 0x40, Err(31)),
        (0, 0, 0x27, Err(31)),
    ] {
        let mut m = bench_bus(false);
        with(|s| {
            s.bench_origin = origin;
            s.nodes[0][0x1300..0x1304].copy_from_slice(&actual.to_le_bytes());
            s.nodes[0][0x130c] = status;
        });
        assert_eq!(m.bench(None, |_, _| true), expected);
        with(|s| assert!(!s.op_seen));
    }
}

#[test]
fn bench_op_before_axis_ready() {
    let mut m = bench_bus(true);
    with(|s| {
        s.nodes[0][0x130c] = 0;
        s.not_ready_ticks = 12;
    });
    assert_eq!(m.bench(limits::request(true).unwrap(), |_, _| true), Ok(787396));
    with(|s| {
        assert!(s.op_seen);
        assert!(s.controls[..20].iter().all(|&cw| cw == 0));
        assert_eq!(s.controls[20], 6);
    });
}

#[test]
fn bench_op_pending_or_mismatched_never_enables() {
    for (delay, delta, error) in [(200, 0, 34), (2, 100, 31)] {
        let mut m = bench_bus(true);
        with(|s| {
            s.nodes[0][0x130c] = 0;
            s.not_ready_ticks = delay;
            s.bench_origin += delta;
        });
        assert_eq!(m.bench(limits::request(true).unwrap(), |_, _| true), Err(error));
        with(|s| {
            assert!(s.op_seen && !s.controls.is_empty());
            assert!(s.controls.iter().all(|&cw| cw == 0));
            assert_eq!(s.nodes[0][0x130], 1);
        });
    }
}

#[test]
fn reset_stale_fmmus_only_in_init() {
    let (mut m, _, _) = setup(1);
    with(|s| {
        let r = &mut s.nodes[0];
        r[4] = 3;
        r[0x600..0x640].fill(0xff);
    });
    assert_eq!(m.reset_fmmus(0), Err(13));
    with(|s| {
        assert_eq!(s.nodes[0][0x60c], 0xff);
        s.nodes[0][0x130] = 1;
    });
    m.transition(0, BusState::PreOp).unwrap();
    with(|s| {
        assert_eq!(s.nodes[0][0x130], 2);
        assert_eq!(s.nodes[0][0x600..0x630], [0; 48]);
        assert_eq!(s.nodes[0][0x630..0x640], [0xff; 16]);
        s.nodes[0][0x130] = 1;
        s.corrupt = true;
    });
    assert_eq!(m.transition(0, BusState::PreOp), Err(25));
    with(|s| assert_eq!(s.nodes[0][0x130], 1));
}

#[test]
fn overlap_two_drives_one_lrw_each() {
    let (mut m, mut c, mut cfg) = setup(2);
    cfg[6] = 1;
    for rec in cfg[8..].chunks_exact_mut(RECORD).take(2) {
        bench_identity().encode(rec.try_into().unwrap());
    }
    with(|s| {
        s.tgzd = true;
        s.nodes[0][0x1300..0x1328].fill(0x11);
        s.nodes[1][0x1300..0x1328].fill(0x22);
    });
    m.chain_call(&mut c, CHAIN_START, &mut cfg).unwrap();
    assert_eq!(c.measured, [6, 0]);
    assert_eq!(c.expected, [6, 0]);
    assert_eq!(c.image[..80], [0; 80]);
    assert_eq!(c.image[80..120], [0x11; 40]);
    assert_eq!(c.image[120..160], [0x22; 40]);
    with(|s| {
        assert_eq!(s.lrw_trace, [(LOGICAL, 40), (LOGICAL + 40, 40)]);
        for r in &s.nodes {
            assert_eq!(r[0x600..0x604], r[0x610..0x614]);
        }
        s.bad_lrw = Some(LOGICAL + 40);
    });
    sleep_until(c.next);
    assert_eq!(m.chain_tick(&mut c), Err(5));
    assert_eq!(c.position, 1);
    assert_eq!(c.seq, 1);
    m.chain_shutdown(&mut c, 5).unwrap();
}

#[test]
fn overlap_rejects_asymmetry_or_blocked_lrw() {
    for blocked in [false, true] {
        let (mut m, mut c, mut cfg) = setup(1);
        cfg[6] = 1;
        if blocked {
            cfg[8 + 16] = 4;
            cfg[8 + 20] = 0;
        }
        assert_eq!(m.chain_call(&mut c, CHAIN_START, &mut cfg), Err(22));
        with(|s| assert_eq!(s.nodes[0][0x130], 2));
    }
}
