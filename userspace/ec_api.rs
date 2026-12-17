// Device ABI: op in low byte, argument in bits 8..39, exact buffer size above.
pub const SCAN: u8 = 0x80;
pub const STATUS: u8 = 0x81;
pub const SET: u8 = 0x82;
pub const INFO: u8 = 0x83;
pub const UPLOAD: u8 = 0x84;
pub const DOWNLOAD: u8 = 0x85;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum BusState {
    Init = 1,
    PreOp = 2,
    SafeOp = 4,
}
impl TryFrom<u8> for BusState {
    type Error = u64;
    fn try_from(v: u8) -> Result<Self, u64> {
        match v {
            1 => Ok(Self::Init),
            2 => Ok(Self::PreOp),
            4 => Ok(Self::SafeOp),
            _ => Err(8),
        }
    }
}
pub fn allowed(op: u8, a: u32, n: usize) -> bool {
    match op {
        7 => a == 0x01300000 && n == 2, // legacy read-only ecprobe
        SCAN => a == 0 && n == 2,
        STATUS => a < 255 && n == 6,
        INFO => a < 255 && n == 24,
        SET => a <= 255 && BusState::try_from(a as u8).is_ok() && n == 1,
        UPLOAD => a as u8 != 255 && n == 5,
        DOWNLOAD => a as u8 != 255 && (1..=4).contains(&n),
        _ => false,
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Status {
    pub raw: u16,
    pub code: u16,
}
#[derive(Clone, Copy, Debug)]
pub struct Device {
    pub position: u8,
    pub station: u16,
    pub alias: u16,
    pub vendor: u32,
    pub product: u32,
    pub revision: u32,
    pub serial: u32,
    pub protocols: u16,
    pub features: u16,
}
#[cfg(test)]
#[test]
fn no_op_or_raw() {
    for x in 0..=255 {
        assert_eq!(allowed(SET, x, 1), matches!(x, 1 | 2 | 4));
        for n in 0..=16 {
            assert!(!allowed(x as u8, 0x1200000, n) || matches!(x, 0x84 | 0x85))
        }
    }
    for c in 0..=14 {
        for a in [0x011f0000, 0x01200000, 0x01210000, 0x10000000] {
            for n in 1..=1486 {
                assert!(!allowed(c, a, n))
            }
        }
    }
    assert!(!allowed(SET, 0x104, 1));
    assert!(!allowed(SET, 4, 2));
    assert!(!allowed(DOWNLOAD, 0, 5));
    assert!(allowed(DOWNLOAD, 0, 4))
}
