// Device Name identifies the family, not the current rating or encoder scale.
pub const INDEX: u16 = 0x1008;
const FAMILY: &[u8] = b"TGZD";

pub fn supported(raw: &[u8]) -> bool {
    raw.strip_suffix(&[0]).unwrap_or(raw) == FAMILY
}
