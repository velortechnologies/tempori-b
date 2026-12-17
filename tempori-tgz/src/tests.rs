use super::*;
extern crate std;
use std::collections::BTreeMap;
struct Mock {
    regs: BTreeMap<(u16, u8), (u32, usize)>,
    al: u16,
    writes: usize,
    ignore: bool,
}
impl Mock {
    fn new() -> Self {
        let regs = [
            ((0x3325, 0), (0xb0, 4)),
            ((0x3425, 0), (0x90, 4)),
            ((0x2303, 0), (7, 4)),
            ((0x6060, 0), (1, 1)),
            ((0x6061, 0), (1, 1)),
            ((0x2010, 0), (500, 4)),
            ((0x60c2, 1), (5, 1)),
            ((0x60c2, 2), (252, 1)),
            ((0x1c12, 0), (1, 1)),
            ((0x1c13, 0), (1, 1)),
            ((0x1c12, 1), (0x1721, 2)),
            ((0x1c13, 1), (0x1b21, 2)),
        ]
        .into_iter()
        .collect();
        Self {
            regs,
            al: 2,
            writes: 0,
            ignore: false,
        }
    }
}
impl Bus for Mock {
    fn identity(&mut self) -> Result<[u32; 3], u64> {
        Ok(ID)
    }
    fn al(&mut self) -> Result<u16, u64> {
        Ok(self.al)
    }
    fn init(&mut self) -> Result<(), u64> {
        self.al = 1;
        Ok(())
    }
    fn read(&mut self, i: u16, s: u8) -> Result<([u8; 4], usize), u64> {
        let (v, n) = self.regs[&(i, s)];
        Ok((v.to_le_bytes(), n))
    }
    fn write(&mut self, i: u16, s: u8, b: &[u8]) -> Result<(), u64> {
        assert_eq!(self.al, 2);
        assert_eq!(self.regs[&(i, s)].1, b.len());
        self.writes += 1;
        if !self.ignore {
            let mut v = [0; 4];
            v[..b.len()].copy_from_slice(b);
            if s == 1 && matches!(i, 0x1c12 | 0x1c13) {
                assert_eq!(self.regs[&(i, 0)].0, 0)
            }
            self.regs.insert((i, s), (u32::from_le_bytes(v), b.len()));
            if i == 0x6060 {
                self.regs.insert((0x6061, 0), (8, 1));
            }
        }
        Ok(())
    }
}
#[test]
fn passes() {
    for us in [500, 2000] {
        let mut b = Mock::new();
        for step in [
            Stage::Mode,
            Stage::Csp,
            Stage::Timing,
            Stage::Mapping,
            Stage::Ready,
        ] {
            if us == 500 && step == Stage::Timing {
                continue;
            }
            b.al = 2;
            assert_eq!(configure_pass(&mut b, us), Ok(step));
            assert_eq!(b.al, if step == Stage::Ready { 2 } else { 1 });
        }
        assert_eq!(b.regs[&(0x2010, 0)].0, us);
        assert_eq!(b.writes, if us == 500 { 8 } else { 11 });
    }
}
#[test]
fn inhibit() {
    for i in [0x3325, 0x3425] {
        for bit in [1, 2, 4] {
            let mut b = Mock::new();
            b.regs.insert((i, 0), (0x90 | bit, 4));
            assert_eq!(configure_pass(&mut b, 500), Err(18));
            assert_eq!(b.writes, 0)
        }
    }
}
#[test]
fn readback() {
    let mut b = Mock::new();
    b.ignore = true;
    assert_eq!(configure_pass(&mut b, 500), Err(11));
    assert_eq!(b.writes, 1);
    assert_eq!(b.al, 1)
}
#[test]
fn sizes_checked() {
    assert_eq!(sizes(ID, NATIVE), Some([44; 2]));
    assert_eq!(sizes([0x666, 9, 11], CSP), None);
    for n in 0..=45 {
        assert_eq!(permits(sizes(ID, CSP), n, false), n == 40);
        assert!(!permits(sizes(ID, CSP), n, true));
        assert_eq!(permits(sizes(ID, NATIVE), n, true), matches!(n, 32 | 44));
    }
}
#[test]
fn signed() {
    let mut b = [0; 40];
    b[..4].copy_from_slice(&(-35i32).to_le_bytes());
    b[12] = 64;
    b[20] = 9;
    b[32] = 33;
    b[34..36].fill(255);
    let [x, y] = feedback(&b).unwrap();
    assert_eq!(
        (x.position, x.status, y.position, y.status, y.torque),
        (-35, 64, 9, 33, -1)
    );
    assert!(feedback(&b[..32]).is_none());
}
#[test]
fn wrap() {
    let mut t = Tracker::default();
    assert_eq!(t.update(i32::MAX), 2147483647);
    assert_eq!(t.update(i32::MIN), 2147483648);
    assert_eq!(t.update(i32::MAX), 2147483647)
}

#[test]
fn csp_position_wire() {
    for v in [772832, 772712, -1, 0, i32::MAX, i32::MIN] {
        let image = csp_position_image(ID, CSP, [40; 2], v).unwrap();
        assert_eq!(&image[..4], &v.to_le_bytes());
        assert_eq!(&image[4..], &[0; 36]);
    }
    assert_eq!(
        &csp_position_image(ID, CSP, [40; 2], 772832).unwrap()[..4],
        &[0xe0, 0xca, 0x0b, 0]
    );
}
#[test]
fn csp_position_profile() {
    for (id, maps, sm) in [
        (ID, NATIVE, [40; 2]),
        ([0x666, 9, 11], CSP, [40; 2]),
        (ID, CSP, [40, 32]),
        (ID, CSP, [44, 40]),
    ] {
        assert!(csp_position_image(id, maps, sm, 0).is_none());
    }
}

#[test]
fn motion_rejects_and_latches() {
    use motion::*;
    let limits = Limits {
        period_ns: 500000,
        step: 8,
        tracking: 16,
        travel: 256,
        transitions: 6,
    };
    for (fault, sw, other, goal, wkc, age) in [
        (Fault::Drive, 0x1237u16, 0u16, 0, [3, 0], 0),
        (Fault::Axis2, 64, 39, 0, [3, 0], 0),
        (Fault::Timing, 64, 0, 0, [3, 0], 500000),
        (Fault::Counter, 64, 0, 0, [2, 0], 0),
        (Fault::Range, 64, 0, i32::MIN, [3, 0], 0),
    ] {
        let mut axis = Axis::new(ID, CSP, [40; 2], limits).unwrap();
        let mut b = [0; 40];
        b[12..14].copy_from_slice(&sw.to_le_bytes());
        b[32..34].copy_from_slice(&other.to_le_bytes());
        let sample = || Sample {
            seq: 1,
            stamp: 0,
            now: age,
            wkc,
            input: &b,
        };
        assert_eq!(axis.update(sample(), goal, false), Err(fault));
        assert_eq!(axis.update(sample(), goal, false), Err(Fault::Latched));
    }
}
#[test]
fn frozen_encoder() {
    use motion::*;
    let mut axis = Axis::new(
        ID,
        CSP,
        [40; 2],
        Limits {
            period_ns: 500000,
            step: 8,
            tracking: 16,
            travel: 256,
            transitions: 6,
        },
    )
    .unwrap();
    for (i, sw) in [64, 33, 35, 39, 39, 39, 39].into_iter().enumerate() {
        let mut input = [0; 40];
        input[12] = sw;
        let seq = i as u64 + 1;
        let stamp = seq * 500000;
        let res = axis.update(
            Sample {
                seq,
                stamp,
                now: stamp,
                wkc: [3, 0],
                input: &input,
            },
            128,
            false,
        );
        if i == 6 {
            assert_eq!(res, Err(Fault::Tracking))
        } else {
            res.unwrap();
        }
    }
}

#[test]
fn port_errors_do_not_retry() {
    use motion::*;
    struct TestPort {
        op: bool,
        puts: u32,
        stops: u32,
    }
    impl Port for TestPort {
        fn snapshot(&mut self) -> Result<Snapshot, u64> {
            let mut input = [0; 40];
            input[12] = 64;
            Ok(Snapshot {
                seq: 1,
                stamp: 1,
                now: 2,
                operational: self.op,
                wkc: [3, 0],
                expected: [3, 0],
                input,
            })
        }
        fn publish(&mut self, _: u64, _: u64, _: &[u8; 40]) -> Result<(), u64> {
            self.puts += 1;
            Err(30)
        }
        fn stop(&mut self) -> Result<(), u64> {
            self.stops += 1;
            Err(29)
        }
    }
    for op in [false, true] {
        let mut p = TestPort {
            op,
            puts: 0,
            stops: 0,
        };
        let mut a = Axis::new(
            ID,
            CSP,
            [40; 2],
            Limits {
                period_ns: 500000,
                step: 8,
                tracking: 16,
                travel: 256,
                transitions: 6,
            },
        )
        .unwrap();
        let failure = a.exchange(&mut p, 0, false).unwrap_err();
        assert_eq!(
            failure.cause,
            if op {
                Cause::Device(30)
            } else {
                Cause::InvalidBus
            }
        );
        assert_eq!(failure.stop_error, Some(29));
        assert_eq!(p.stops, 1);
        assert_eq!(
            a.exchange(&mut p, 0, false).unwrap_err().cause,
            Cause::Axis(Fault::Latched)
        );
        assert_eq!(p.puts, op as u32);
    }
}

#[test]
fn tgzd_after_power_cycle_is_not_csp_ready() {
    let mut b = Mock::new();
    b.regs.insert((0x3325, 0), (0xb2, 4));
    b.regs.insert((0x3425, 0), (0x92, 4));
    let maps = [b.regs[&(0x1c12, 1)].0, b.regs[&(0x1c13, 1)].0];
    assert_eq!(maps, NATIVE);
    assert_eq!(configure_pass(&mut b, 500), Err(18));
    assert_eq!(b.writes, 0);
    assert!(csp_position_image(ID, maps, [40; 2], 772832).is_none());
}

fn mode_fixture() -> Mock {
    let mut b = Mock::new();
    b.regs.insert((0x2303, 0), (3, 4));
    b.regs.insert((0x1c12, 1), (CSP[0], 2));
    b.regs.insert((0x1c13, 1), (CSP[1], 2));
    b
}
#[test]
fn explicit_csp_one_write() {
    let mut b = mode_fixture();
    let mut expected = b.regs.clone();
    expected.insert((0x6060, 0), (8, 1));
    expected.insert((0x6061, 0), (8, 1));
    assert_eq!(set_axis1_csp(&mut b), Ok(true));
    assert_eq!(set_axis1_csp(&mut b), Ok(false));
    assert_eq!(b.regs, expected);
    assert_eq!((b.writes, b.al), (1, 2));
}
#[test]
fn explicit_csp_no_write() {
    for (key, v) in [
        ((0x3325, 0), 0xb3),
        ((0x3325, 0), 0xb6),
        ((0x3425, 0), 0x83),
        ((0x3425, 0), 0x86),
        ((0x2303, 0), 7),
        ((0x1c12, 1), NATIVE[0]),
        ((0x1c13, 1), NATIVE[1]),
        ((0x6060, 0), 8),
    ] {
        let mut b = mode_fixture();
        b.regs.get_mut(&key).unwrap().0 = v;
        assert!(set_axis1_csp(&mut b).is_err());
        assert_eq!(b.writes, 0);
    }
    let mut b = mode_fixture();
    b.al = 4;
    assert_eq!(set_axis1_csp(&mut b), Err(18));
    assert_eq!(b.writes, 0);
}
#[test]
fn explicit_csp_readback() {
    let mut b = mode_fixture();
    b.ignore = true;
    assert_eq!(set_axis1_csp(&mut b), Err(11));
    assert_eq!(b.writes, 1);
}

#[test]
fn explicit_csp_2ms() {
    let mut b = mode_fixture();
    assert_eq!(set_axis1_csp_period(&mut b, 2000), Ok(true));
    assert_eq!(b.regs[&(0x2010, 0)], (2000, 4));
    assert_eq!(b.regs[&(0x60c2, 1)], (200, 1));
    assert_eq!(b.regs[&(0x60c2, 2)], (251, 1));
    assert_eq!(set_axis1_csp_period(&mut b, 2000), Ok(false));
    assert_eq!((b.writes, b.al), (4, 2));
}
#[test]
fn explicit_timing_refusals() {
    let mut b = mode_fixture();
    assert_eq!(set_axis1_csp_period(&mut b, 0), Err(26));
    assert_eq!(b.writes, 0);
    set_axis1_csp(&mut b).unwrap();
    b.ignore = true;
    assert_eq!(set_axis1_csp_period(&mut b, 2000), Err(11));
    assert_eq!(b.writes, 2);
}

#[test]
fn explicit_csp_hw_input_is_not_sw_enable() {
    for a in [0xb0, 0xb2] {
        for b in [0x80, 0x82] {
            let mut bus = mode_fixture();
            bus.regs.insert((0x3325, 0), (a, 4));
            bus.regs.insert((0x3425, 0), (b, 4));
            assert_eq!(set_axis1_csp_period(&mut bus, 2000), Ok(true));
            assert_eq!((bus.al, bus.writes), (2, 4));
        }
    }
}
