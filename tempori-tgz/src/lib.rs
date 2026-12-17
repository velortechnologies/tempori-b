#![no_std]
//! Swissmek TGZD, revision 10. No automatic bus startup or drive enable.
pub const ID: [u32; 3] = [0x666, 9, 10];
pub const CSP: [u32; 2] = [0x1701, 0x1b01];
pub const NATIVE: [u32; 2] = [0x1721, 0x1b21];
pub fn sizes(id: [u32; 3], maps: [u32; 2]) -> Option<[u16; 2]> {
    if id != ID {
        return None;
    }
    match maps {
        CSP => Some([40; 2]),
        NATIVE => Some([44; 2]),
        _ => None,
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Feedback {
    pub position: i32,
    pub status: u16,
    pub torque: i16,
}
pub fn feedback(b: &[u8]) -> Option<[Feedback; 2]> {
    if b.len() != 40 {
        return None;
    }
    Some(core::array::from_fn(|i| {
        let a = &b[i * 20..];
        Feedback {
            position: i32::from_le_bytes(a[..4].try_into().unwrap()),
            status: u16::from_le_bytes([a[12], a[13]]),
            torque: i16::from_le_bytes([a[14], a[15]]),
        }
    }))
}
#[derive(Default)]
pub struct Tracker(Option<i32>, i64);
impl Tracker {
    pub fn update(&mut self, v: i32) -> i64 {
        self.1 += self.0.map_or(v, |old| v.wrapping_sub(old)) as i64;
        self.0 = Some(v);
        self.1
    }
}
/// Transport must address the single exclusively held station.
pub trait Bus {
    fn identity(&mut self) -> Result<[u32; 3], u64>;
    fn al(&mut self) -> Result<u16, u64>;
    fn read(&mut self, index: u16, sub: u8) -> Result<([u8; 4], usize), u64>;
    fn write(&mut self, index: u16, sub: u8, b: &[u8]) -> Result<(), u64>;
    fn init(&mut self) -> Result<(), u64>;
}
fn get(b: &mut impl Bus, i: u16, s: u8, n: usize) -> Result<u32, u64> {
    let (mut data, len) = b.read(i, s)?;
    if len != n {
        return Err(11);
    }
    data[n..].fill(0);
    Ok(u32::from_le_bytes(data))
}
// HW Enable is an input, not a power-stage or software-enable indication.
pub const fn axis_inactive(status: u32) -> bool {
    status & 0b101 == 0
}

fn guard(b: &mut impl Bus) -> Result<(), u64> {
    if b.al()? != 2
        || !axis_inactive(get(b, 0x3325, 0, 4)?)
        || !axis_inactive(get(b, 0x3425, 0, 4)?)
    {
        return Err(18);
    }
    Ok(())
}
fn put(b: &mut impl Bus, i: u16, s: u8, n: usize, v: u32) -> Result<(), u64> {
    guard(b)?;
    if !matches!(i, 0x6060 | 0x2010 | 0x60c2) {
        require_hw_off(b)?;
    }
    b.write(i, s, &v.to_le_bytes()[..n])?;
    if get(b, i, s, n)? != v {
        return Err(11);
    }
    Ok(())
}
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Stage {
    Mode,
    Csp,
    Timing,
    Mapping,
    Ready,
}
/// Explicit PRE-OP commissioning only. No AL transitions, enable, or flash save.
/// Requires independent motion inhibition. A failed readback is not a rollback.
pub fn set_axis1_csp(b: &mut impl Bus) -> Result<bool, u64> {
    if b.identity()? != ID {
        return Err(3);
    }
    guard(b)?;
    if get(b, 0x2303, 0, 4)? != 3 {
        return Err(3);
    }
    for (i, map) in [(0x1c12, CSP[0]), (0x1c13, CSP[1])] {
        if get(b, i, 0, 1)? != 1 || get(b, i, 1, 2)? != map {
            return Err(3);
        }
    }
    let changed = get(b, 0x6060, 0, 1)? != 8;
    if changed {
        put(b, 0x6060, 0, 1, 8)?;
    }
    if get(b, 0x6061, 0, 1)? != 8 {
        return Err(11);
    }
    guard(b)?;
    Ok(changed)
}
fn interpolation_matches(b: &mut impl Bus, us: u32) -> Result<bool, u64> {
    let value = get(b, 0x60c2, 1, 1)?;
    let exp = get(b, 0x60c2, 2, 1)? as i8;
    Ok((9i32 + exp as i32)
        .try_into()
        .ok()
        .and_then(|e| 10u64.checked_pow(e))
        .and_then(|m| m.checked_mul(value as u64))
        == Some(us as u64 * 1000))
}

fn set_timing(b: &mut impl Bus, us: u32) -> Result<bool, u64> {
    let t = get(b, 0x2010, 0, 4)?;
    let matches = interpolation_matches(b, us)?;
    if t != us || !matches {
        if t != us {
            put(b, 0x2010, 0, 4, us)?
        }
        if !matches {
            let (v, e) = if us % 10 == 0 && us / 10 <= 255 {
                ((us / 10) as u8, -5i8)
            } else if us % 100 == 0 && us / 100 <= 255 {
                ((us / 100) as u8, -4)
            } else {
                ((us / 1000) as u8, -3)
            };
            put(b, 0x60c2, 1, 1, v as u32)?;
            put(b, 0x60c2, 2, 1, e as u8 as u32)?;
        }
        if get(b, 0x2010, 0, 4)? != us || !interpolation_matches(b, us)? {
            return Err(11);
        }
        return Ok(true);
    }
    Ok(false)
}

/// Set CSP and the shared cycle in PRE-OP. Never retries a failed write.
pub fn set_axis1_csp_period(b: &mut impl Bus, us: u32) -> Result<bool, u64> {
    if !matches!(us, 500 | 1000 | 2000) {
        return Err(26);
    }
    let mode = set_axis1_csp(b)?;
    let timing = set_timing(b, us)?;
    guard(b)?;
    if get(b, 0x6060, 0, 1)? != 8 || get(b, 0x6061, 0, 1)? != 8 {
        return Err(11);
    }
    Ok(mode || timing)
}

fn stage(b: &mut impl Bus, us: u32) -> Result<Stage, u64> {
    if get(b, 0x2303, 0, 4)? != 3 {
        put(b, 0x2303, 0, 4, 3)?;
        return Ok(Stage::Mode);
    }
    if get(b, 0x6060, 0, 1)? != 8 || get(b, 0x6061, 0, 1)? != 8 {
        put(b, 0x6060, 0, 1, 8)?;
        if get(b, 0x6061, 0, 1)? != 8 {
            return Err(11);
        }
        return Ok(Stage::Csp);
    }

    if set_timing(b, us)? {
        return Ok(Stage::Timing);
    }
    let mut result = Stage::Ready;
    for (i, p) in [(0x1c12, CSP[0]), (0x1c13, CSP[1])] {
        let n = get(b, i, 0, 1)?;
        if n > 1 {
            return Err(11);
        }
        if n == 0 || get(b, i, 1, 2)? != p {
            put(b, i, 0, 1, 0)?;
            put(b, i, 1, 2, p)?;
            put(b, i, 0, 1, 1)?;
            if get(b, i, 1, 2)? != p {
                return Err(11);
            }
            result = Stage::Mapping
        }
    }
    Ok(result)
}
// Full commissioning can change D-Mode and remap PDOs, unlike set-csp.
fn require_hw_off(b: &mut impl Bus) -> Result<(), u64> {
    if get(b, 0x3325, 0, 4)? & 2 != 0 || get(b, 0x3425, 0, 4)? & 2 != 0 {
        return Err(18);
    }
    Ok(())
}
/// Requires externally inhibited motion and an exclusive PRE-OP bus.
/// One pass only. After changes restart from INIT; never retries a failed write.
pub fn configure_pass(b: &mut impl Bus, us: u32) -> Result<Stage, u64> {
    if !(100..=25000).contains(&us)
        || us % 10 != 0
        || (us > 2550 && us % 100 != 0)
        || b.identity()? != ID
    {
        return Err(3);
    }
    guard(b)?;
    require_hw_off(b)?;
    match stage(b, us) {
        Ok(Stage::Ready) => Ok(Stage::Ready),
        other => {
            b.init()?;
            if b.al()? != 1 {
                return Err(13);
            }
            other
        }
    }
}
#[cfg(target_os = "none")]
mod adapter {
    use super::*;
    use tempori::ethercat::{BusState, Ethercat};
    impl Bus for Ethercat {
        fn identity(&mut self) -> Result<[u32; 3], u64> {
            if self.scan()? != 1 {
                return Err(3);
            }
            let d = self.device(0)?;
            Ok([d.vendor, d.product, d.revision])
        }
        fn al(&mut self) -> Result<u16, u64> {
            let s = self.state(0)?;
            if s.code != 0 {
                return Err(13);
            }
            Ok(s.raw)
        }
        fn read(&mut self, i: u16, s: u8) -> Result<([u8; 4], usize), u64> {
            let mut a = [0; 4];
            let n = self.sdo_read(0, i, s, &mut a)?;
            Ok((a, n))
        }
        fn write(&mut self, i: u16, s: u8, b: &[u8]) -> Result<(), u64> {
            self.sdo_write(0, i, s, b)
        }
        fn init(&mut self) -> Result<(), u64> {
            if self.set_state(BusState::Init)? != 1 {
                return Err(5);
            }
            Ok(())
        }
    }
}
/// Validated input sizes; the original bench OP path is Native-only.
pub fn permits(profile: Option<[u16; 2]>, actual: usize, cycle: bool) -> bool {
    match profile {
        Some([44, 44]) => matches!(actual, 32 | 44),
        Some([40, 40]) => actual == 40 && !cycle,
        _ => false,
    }
}
#[cfg(test)]
mod tests;

/// Encode the axis-1 target for the fixed 0x1701 layout only.
/// No drive enable or transport. Zero control words are not a safety interlock.
pub fn csp_position_image(
    id: [u32; 3],
    maps: [u32; 2],
    sm: [u16; 2],
    target: i32,
) -> Option<[u8; 40]> {
    if id != ID || maps != CSP || sm != [40, 40] {
        return None;
    }
    let mut image = [0; 40];
    image[..4].copy_from_slice(&target.to_le_bytes());
    Some(image)
}

pub use tempori_cia402 as cia402;
pub mod motion;

pub mod bench;
