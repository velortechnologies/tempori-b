//! Single-station commissioning policy, not a safety function.
use super::{
    CSP, ID,
    cia402::{Phase, State, decode},
    feedback,
    motion::{Axis, Limits, Sample},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Profile {
    pub period: u32,
    current_limit: u16,
}
impl Profile {
    // No implicit current allowance. Ceiling in permille of independently
    // verified M-Ipeak; never round the allowance upward.
    pub const fn new(period: u32, permille: u32) -> Option<Self> {
        Self::bounded(period, permille, 10)
    }

    /// Explicit 2 ms demo only; do not raise the generic commissioning ceiling.
    pub const fn demo_2ms(period: u32, permille: u32) -> Option<Self> {
        if period != 2_000_000 {
            return None;
        }
        Self::bounded(period, permille, 100)
    }

    const fn bounded(period: u32, permille: u32, ceiling: u32) -> Option<Self> {
        if permille == 0 || permille > ceiling
            || !matches!(period, 500000 | 1000000 | 2000000)
        {
            return None;
        }
        Some(Self {
            period,
            current_limit: (32767 - 32767 * permille / 1000) as u16,
        })
    }
}
pub fn hold(position: i32) -> [u8; 40] {
    let mut b = [0; 40];
    b[..4].copy_from_slice(&position.to_le_bytes());
    for off in [16, 36] {
        b[off..off + 2].copy_from_slice(&32767u16.to_le_bytes());
    }
    b
}
/// Disabled outputs only. NotReady is not an EtherCAT AL state.
/// Never interpret a pending axis as permission to enable it.
pub fn passive_feedback(input: &[u8]) -> Result<Option<i32>, u64> {
    let [a, b] = feedback(input).ok_or(31u64)?;
    if b.status & 4 != 0 {
        return Err(31);
    }
    match decode(a.status) {
        State::NotReady => Ok(None),
        State::Disabled => Ok(Some(a.position)),
        _ => Err(31),
    }
}

/// A zero 0x6064 is valid. Only the statusword describes the CiA 402 state.
pub fn check_stationary(input: &[u8], origin: i32) -> Result<(), u64> {
    match passive_feedback(input)? {
        None => Err(34),
        Some(pos) if pos.abs_diff(origin) <= 2 => Ok(()),
        _ => Err(31),
    }
}
pub fn stationary(input: &[u8], origin: i32) -> bool {
    check_stationary(input, origin).is_ok()
}
pub struct Stroke {
    axis: Axis,
    origin: i32,
    goal: i32,
    ticks: u32,
    elapsed: u32,
    profile: Profile,
    settled: u8,
    stopping: bool,
}
impl Stroke {
    pub fn new(profile: Profile, origin: i32, distance: i32, ticks: u32) -> Option<Self> {
        if !(1..=14564).contains(&distance) || !(1..=1200).contains(&ticks) {
            return None;
        }
        let step = (distance as u32).div_ceil(ticks) as i32;
        let axis = Axis::new(
            ID,
            CSP,
            [40; 2],
            Limits {
                period_ns: profile.period as u64,
                step,
                travel: distance as u32 + 24,
                tracking: 16,
                transitions: 64,
            },
        )
        .ok()?;
        Some(Self {
            axis,
            origin,
            goal: origin.checked_add(distance)?,
            ticks,
            elapsed: 0,
            profile,
            settled: 0,
            stopping: false,
        })
    }
    pub fn goal(&self) -> i32 {
        self.goal
    }
    pub fn sample(&mut self, s: Sample<'_>) -> Result<([u8; 40], bool), u64> {
        let a = feedback(s.input).ok_or(31u64)?[0];
        if a.position.abs_diff(self.origin) > self.goal.abs_diff(self.origin) + 24 || a.status & 0x2000 != 0 {
            return Err(31);
        }
        let running = self.axis.phase() == Phase::Running;
        if running && self.elapsed == self.ticks && a.position.abs_diff(self.goal) <= 2 {
            self.settled = self.settled.saturating_add(1);
            if self.settled >= 8 {
                self.stopping = true;
            }
        } else {
            self.settled = 0;
        }
        if running && self.elapsed < self.ticks {
            self.elapsed += 1;
        }
        // Absolute interpolation keeps rounding error below half a count.
        let distance = self.goal.abs_diff(self.origin);
        let target = self.origin + ((distance * self.elapsed + self.ticks / 2) / self.ticks) as i32;
        let mut out = self
            .axis
            .update(s, target, self.stopping)
            .map_err(|_| 31u64)?;
        out[16..18].copy_from_slice(&self.profile.current_limit.to_le_bytes());
        out[36..38].copy_from_slice(&32767u16.to_le_bytes());
        let done = self.axis.phase() == Phase::Stopped;
        if done && a.position.abs_diff(self.goal) > 2 {
            return Err(31);
        }
        Ok((out, done))
    }
}
