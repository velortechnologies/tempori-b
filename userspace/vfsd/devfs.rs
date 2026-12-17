//! CPU0 view of the scheduled userspace device table. No PID disclosure.
use super::{Backend, entry};
pub struct Dev;
fn node() -> Option<[u8; 4]> {
    let v = tempori::bootctl::request(40) & 511;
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
        let g = tempori::bootctl::request(40);
        let has = g >= 0 && g & 512 != 0;
        if i == 0 && has {
            return entry(b"gpio0", false, out);
        }
        if i != has as u64 {
            return 0;
        }
        node().map_or(0, |n| entry(&n, false, out))
    }
    fn read(&self, p: &[u8], _off: u64, _out: &mut [u8]) -> i64 {
        if p == b"/" {
            return -21;
        }
        let g = tempori::bootctl::request(40);
        if (p == b"/gpio0" && g >= 0 && g & 512 != 0)
            || node().is_some_and(|n| p.strip_prefix(b"/") == Some(n.as_slice()))
        {
            -95
        } else {
            -2
        }
    }
}
