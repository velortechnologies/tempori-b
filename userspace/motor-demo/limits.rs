// Demo policy only. No unit identifiers or assumed current allowance.
use super::fixed::bench::Profile;

#[path = "timing.rs"]
mod timing;
pub const PERIOD_US: u32 = timing::PERIOD_US;
const CURRENT_PERMILLE: Option<u32> = None;

pub fn request(stroke: bool) -> Result<Option<Profile>, ()> {
    if stroke {
        CURRENT_PERMILLE
            .and_then(|current| Profile::new(PERIOD_US * 1000, current))
            .map(Some)
            .ok_or(())
    } else {
        Ok(None)
    }
}
