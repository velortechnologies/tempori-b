use super::{Backend, entry};
/// Bit of the device mask that announces the USB block endpoint `sda`.
const SDA_BIT: i64 = 1 << 16;
pub struct Dev;
pub struct EthercatOnly;
fn node(mut index: u64, only: bool, out: &mut [u8]) -> i64 {
    let g = tempori::bootctl::request(40);
    if g < 0 {
        return 0;
    }
    if !only {
        let mask = tempori::net::devices();
        for (bit, name) in [(3, b"net".as_slice()), (1, b"eth0"), (2, b"wlan0")] {
            if mask & bit != 0 {
                if index == 0 {
                    return entry(name, false, out);
                }
                index -= 1
            }
        }
        if g & 512 != 0 {
            if index == 0 {
                return entry(b"gpio0", false, out);
            }
            index -= 1
        }
        let v = g & 511;
        if (256..=265).contains(&v) {
            if index == 0 {
                return entry(&[b'i', b'2', b'c', b'0' + (v - 256) as u8], false, out);
            }
            index -= 1;
        }
        if g & SDA_BIT != 0 {
            if index == 0 {
                return entry(b"sda", false, out);
            }
            index -= 1;
        }
    }
    let id = (g >> 10) & 15;
    if index == 0 && (1..=10).contains(&id) {
        let mut name = *b"ethercat0";
        name[8] += id as u8 - 1;
        return entry(&name, false, out);
    }
    0
}
macro_rules! backend {
    ($t:ty,$only:expr) => {
        impl Backend for $t {
            fn list(&self, p: &[u8], i: u64, out: &mut [u8]) -> i64 {
                if p != b"/" {
                    return -2;
                }
                node(i, $only, out)
            }
            fn read(&self, p: &[u8], _: u64, _: &mut [u8]) -> i64 {
                if p == b"/" {
                    return -21;
                }
                let mut buf = [0; 16];
                for i in 0..6 {
                    let n = node(i, $only, &mut buf);
                    if n <= 0 {
                        break;
                    }
                    if p.strip_prefix(b"/") == Some(&buf[..n as usize]) {
                        return -95;
                    }
                }
                -2
            }
        }
    };
}
backend!(Dev, false);
backend!(EthercatOnly, true);
