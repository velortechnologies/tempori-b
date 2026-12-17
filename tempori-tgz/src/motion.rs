//! Pure one-axis CSP calculations, with no transport or autonomous restart.
use super::{
    cia402::{Phase, Session},
    *,
};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    Profile,
    Timing,
    Counter,
    Axis2,
    Drive,
    Tracking,
    Range,
    Latched,
}
#[derive(Clone, Copy)]
pub struct Limits {
    pub period_ns: u64,
    pub step: i32,
    pub travel: u32,
    pub tracking: u32,
    pub transitions: u16,
}
pub struct Sample<'a> {
    pub seq: u64,
    pub stamp: u64,
    pub now: u64,
    pub wkc: [u16; 2],
    pub input: &'a [u8],
}
pub struct Axis {
    limits: Limits,
    session: Session,
    failed: bool,
    previous: Option<(u64, u64, i32, i32)>,
}
impl Axis {
    pub fn new(id: [u32; 3], mapping: [u32; 2], sizes: [u16; 2], l: Limits) -> Result<Self, Fault> {
        if id != ID
            || mapping != CSP
            || sizes != [40; 2]
            || !(250000..=10000000).contains(&l.period_ns)
            || l.step <= 0
            || l.travel == 0
            || l.travel > i32::MAX as u32
            || l.step as u32 > l.tracking
            || l.tracking > l.travel
            || l.transitions == 0
        {
            return Err(Fault::Profile);
        }
        Ok(Self {
            limits: l,
            session: Session::new(l.transitions),
            failed: false,
            previous: None,
        })
    }
    pub fn phase(&self) -> Phase {
        if self.failed {
            Phase::Tripped
        } else {
            self.session.phase()
        }
    }
    /// Single LRW station only. The first target is sampled, never a saved setpoint.
    pub fn update(&mut self, s: Sample<'_>, goal: i32, stop: bool) -> Result<[u8; 40], Fault> {
        if self.failed {
            return Err(Fault::Latched);
        }
        self.failed = true;
        let l = self.limits;
        if s.wkc != [3, 0] {
            return Err(Fault::Counter);
        }
        if s.seq == 0 || !matches!(s.now.checked_sub(s.stamp),Some(age) if age<l.period_ns) {
            return Err(Fault::Timing);
        }
        let [a, b] = feedback(s.input).ok_or(Fault::Profile)?;
        if b.status & 4 != 0 {
            return Err(Fault::Axis2);
        }
        let (origin, last) = if let Some((seq, stamp, origin, target)) = self.previous {
            if seq.checked_add(1) != Some(s.seq)
                || s.stamp <= stamp
                || s.stamp - stamp >= 2 * l.period_ns
            {
                return Err(Fault::Timing);
            }
            if a.position.abs_diff(target) > l.tracking {
                return Err(Fault::Tracking);
            }
            (origin, target)
        } else {
            (a.position, a.position)
        };
        if (!stop && goal.abs_diff(origin) > l.travel) || a.position.abs_diff(origin) > l.travel {
            return Err(Fault::Range);
        }
        let word = self
            .session
            .step(a.status, stop)
            .map_err(|_| Fault::Drive)?;
        let target = if self.session.phase() == Phase::Running {
            let step = i64::from(l.step);
            last.checked_add((i64::from(goal) - i64::from(last)).clamp(-step, step) as i32)
                .ok_or(Fault::Range)?
        } else {
            a.position
        };
        let mut out = csp_position_image(ID, CSP, [40; 2], target).ok_or(Fault::Profile)?;
        out[12..14].copy_from_slice(&word.to_le_bytes());
        self.previous = Some((s.seq, s.stamp, origin, target));
        self.failed = false;
        Ok(out)
    }
}

/// Sample envelope shared by the device adapter and test transport.
pub struct Snapshot {
    pub seq: u64,
    pub stamp: u64,
    pub now: u64,
    pub operational: bool,
    pub wkc: [u16; 2],
    pub expected: [u16; 2],
    pub input: [u8; 40],
}
pub trait Port {
    fn snapshot(&mut self) -> Result<Snapshot, u64>;
    fn publish(&mut self, seq: u64, stamp: u64, output: &[u8; 40]) -> Result<(), u64>;
    fn stop(&mut self) -> Result<(), u64>;
}
#[derive(Debug, PartialEq, Eq)]
pub enum Cause {
    Device(u64),
    InvalidBus,
    Axis(Fault),
}
#[derive(Debug, PartialEq, Eq)]
pub struct Failure {
    pub cause: Cause,
    pub stop_error: Option<u64>,
}
impl Axis {
    /// One cycle of an already authorized chain; never starts a bus or re-arms.
    pub fn exchange(
        &mut self,
        port: &mut impl Port,
        goal: i32,
        stop: bool,
    ) -> Result<Phase, Failure> {
        let res = (|| {
            if self.failed {
                return Err(Cause::Axis(Fault::Latched));
            }
            let s = port.snapshot().map_err(Cause::Device)?;
            if !s.operational || s.expected != [3, 0] {
                return Err(Cause::InvalidBus);
            }
            let out = self
                .update(
                    Sample {
                        seq: s.seq,
                        stamp: s.stamp,
                        now: s.now,
                        wkc: s.wkc,
                        input: &s.input,
                    },
                    goal,
                    stop,
                )
                .map_err(Cause::Axis)?;
            port.publish(s.seq, s.stamp, &out).map_err(Cause::Device)?;
            Ok(self.phase())
        })();
        res.map_err(|cause| {
            self.failed = true;
            Failure {
                cause,
                stop_error: port.stop().err(),
            }
        })
    }
}
#[cfg(target_os = "none")]
pub struct Device<'a> {
    ec: &'a mut tempori::ethercat::Ethercat,
    last: Option<tempori::ethercat::ChainStatus>,
}
#[cfg(target_os = "none")]
impl<'a> Device<'a> {
    pub fn attach(ec: &'a mut tempori::ethercat::Ethercat) -> Self {
        Self { ec, last: None }
    }
}
#[cfg(target_os = "none")]
impl Port for Device<'_> {
    fn snapshot(&mut self) -> Result<Snapshot, u64> {
        self.last = None;
        let mut b = [0; 80];
        let s = self.ec.chain_snapshot(&mut b)?;
        if s.inputs != 40 || s.outputs != 40 || s.fault_position.is_some() {
            return Err(8);
        }
        self.last = Some(s);
        Ok(Snapshot {
            seq: s.seq,
            stamp: s.timestamp_ns,
            now: tempori::process::now(),
            operational: s.operational,
            wkc: s.measured,
            expected: s.expected,
            input: b[40..].try_into().unwrap(),
        })
    }
    fn publish(&mut self, seq: u64, stamp: u64, out: &[u8; 40]) -> Result<(), u64> {
        let s = self.last.take().ok_or(30u64)?;
        if (s.seq, s.timestamp_ns) != (seq, stamp) || !s.operational {
            return Err(30);
        }
        self.ec.chain_publish_for(&s, out)
    }
    fn stop(&mut self) -> Result<(), u64> {
        self.last = None;
        self.ec.stop_chain()
    }
}
