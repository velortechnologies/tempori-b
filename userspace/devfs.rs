//! Device path protocol for scheduled EL0 clients. One decimal instance (v1).
pub const REGISTER: u64 = 0x52454700;
pub const OPEN: u64 = 0x4f504e00;
pub fn instance(path: &str) -> Option<u8> {
    let [n] = path.strip_prefix("/bird/dev/i2c")?.as_bytes() else {
        return None;
    };
    n.is_ascii_digit().then(|| n - b'0')
}
pub fn arg(id: u8) -> Option<u64> {
    if id > 9 {
        return None;
    }
    Some(u64::from_le_bytes([
        b'-',
        b'i',
        b' ',
        b'0' + id,
        0,
        0,
        0,
        0,
    ]))
}
pub fn parse(arg: u64) -> Option<u8> {
    let id = arg.to_le_bytes()[3].checked_sub(b'0')?;
    (self::arg(id)? == arg).then_some(id)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canonical() {
        for id in 0..10 {
            assert_eq!(parse(arg(id).unwrap()), Some(id))
        }
        assert_eq!(instance("/bird/dev/i2c0"), Some(0));
        for p in [
            "/dev/i2c0",
            "/bird/dev/i2c",
            "/bird/dev/i2c00",
            "/bird/dev/i2c0/",
            "/bird/dev/i2c-",
            "/bird/dev/i2cX",
        ] {
            assert_eq!(instance(p), None)
        }
        assert_eq!(parse(0), None);
        assert_eq!(arg(10), None);
    }
}
