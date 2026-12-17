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
