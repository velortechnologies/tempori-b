// Device Name is a candidate source; verify on the actual firmware before use.
pub const INDEX: u16 = 0x1008;
const MODELS: &[&[u8]] = &[b"TGZD-48-15-30-ETH"];

pub fn supported(raw: &[u8]) -> bool {
    let name = raw.strip_suffix(&[0]).unwrap_or(raw);
    MODELS.contains(&name)
}
