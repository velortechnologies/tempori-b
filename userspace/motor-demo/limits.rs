// Demo policy only. No unit identifiers or assumed current allowance.
use super::fixed::bench::Profile;

const LIMITS: Option<Profile> = None;

pub fn request(stroke: bool) -> Result<Option<Profile>, ()> {
    if stroke {
        LIMITS.map(Some).ok_or(())
    } else {
        Ok(None)
    }
}
