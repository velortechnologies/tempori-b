// Demo policy only. Axis 1 current allowance in thousandths of M-Ipeak.
use super::fixed::bench::Profile;

#[path = "timing.rs"]
mod timing;
pub const PERIOD_US: u32 = timing::PERIOD_US;
const CURRENT_PERMILLE: u32 = 100; // 10%

pub fn request(stroke: bool) -> Result<Option<Profile>, ()> {
    if stroke {
        Profile::demo_2ms(PERIOD_US * 1000, CURRENT_PERMILLE)
            .map(Some)
            .ok_or(())
    } else {
        Ok(None)
    }
}

// Demo waypoints, not individual EtherCAT setpoints. Convert at compile time.
const ANGLE_DEG: f64 = 5.0;
const STEP_DEG: f64 = 0.2;
const SPEED_DEG_S: f64 = 2.5;
const COUNTS_PER_TURN: f64 = 1_048_576.0;
const STEPS: u32 = (ANGLE_DEG / STEP_DEG + 0.5) as u32;
const TICKS_PER_STEP: u32 = (STEP_DEG * 1_000_000.0 / (SPEED_DEG_S * PERIOD_US as f64) + 0.5) as u32;
pub const TICKS: u32 = STEPS * TICKS_PER_STEP;
pub const DISTANCE: i32 = (ANGLE_DEG * COUNTS_PER_TURN / 360.0 + 0.5) as i32;
const _: () = {
    assert!(ANGLE_DEG > 0.0 && ANGLE_DEG <= 5.0 && STEP_DEG > 0.0);
    assert!(SPEED_DEG_S > 0.0 && TICKS_PER_STEP > 0 && TICKS <= 1200);
    assert!((STEPS as f64 * STEP_DEG - ANGLE_DEG).abs() < 1e-8);
};
