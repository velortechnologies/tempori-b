// Fixed TGZD native image. This bench mode never accepts enable/control,
// torque, current limit, or vendor reserved fields from a client.
pub const PERIOD: u64 = 2_000_000;
pub const LEASE: u64 = 50_000_000;
#[derive(Default)]
pub struct Cycle {
    pub output: Image,
    pub input: Image,
    pub seq: u64,
    pub last: u64,
    pub next: u64,
    pub expires: u64,
    pub size: usize,
    pub wkc: [u16; 2],
    pub rx: u16,
    pub tx: u16,
    pub active: bool,
    pub missed: u32,
}
#[derive(Clone, Copy)]
pub struct Image(pub [u8; 44]);
impl Default for Image {
    fn default() -> Self {
        Self([0; 44])
    }
}
pub fn permitted(b: &[u8]) -> bool {
    b.len() == 44 && b[8..16] == [0; 8] && b[24..] == [0; 20]
}
pub fn powered(b: &[u8; 44]) -> bool {
    (b[20] | b[24]) & 1 != 0
}
#[cfg(test)]
#[test]
fn guards() {
    let mut b = [0; 44];
    assert!(permitted(&b));
    for i in [8, 9, 10, 11, 12, 15, 24, 25, 26, 27, 30, 43] {
        b[i] = 2;
        assert!(!permitted(&b));
        b[i] = 0
    }
    for i in [20, 24] {
        b[i] = 1;
        assert!(powered(&b));
        b[i] = 0
    }
}
pub fn matches_size(b: &[u8], size: usize) -> bool {
    match size {
        32 => b == [0; 44],
        44 => permitted(b),
        _ => false,
    }
}
#[cfg(test)]
#[test]
fn narrow() {
    let mut b = [0; 44];
    assert!(matches_size(&b, 32));
    for i in 0..44 {
        b[i] = 1;
        assert!(!matches_size(&b, 32));
        b[i] = 0
    }
}
