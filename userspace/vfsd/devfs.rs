//! CPU0 view of the scheduled userspace device table. No PID disclosure.
use super::{Backend, entry};
pub struct Dev;
fn node() -> Option<[u8; 4]> {
    let v = tempori::bootctl::request(40);
    if !(0x100..=0x109).contains(&v) {
        return None;
    }
    Some([b'i', b'2', b'c', b'0' + (v - 0x100) as u8])
}
impl Backend for Dev {
    fn list(&self, p: &[u8], i: u64, out: &mut [u8]) -> i64 {
        if p != b"/" {
            return -2;
        }
        if i != 0 {
            return 0;
        }
        node().map_or(0, |n| entry(&n, false, out))
    }
    fn read(&self, p: &[u8], _off: u64, _out: &mut [u8]) -> i64 {
        if p == b"/" {
            return -21;
        }
        if node().is_some_and(|n| p.strip_prefix(b"/") == Some(n.as_slice())) {
            -95
        } else {
            -2
        }
    }
}
