//! Console management SDK. The supervisor owns the configuration lane.
use super::bootctl::request;
pub struct Network(());
impl Network {
    pub fn open(path: &str) -> Result<Self, u64> {
        if path != "/bird/dev/net" || !(1..=3).contains(&request(180)) {
            return Err(8);
        }
        Ok(Self(()))
    }
    pub fn change(&self, op: u8, dev: u8, addr: [u8; 4], bits: u8, gw: [u8; 4]) -> Result<(), u64> {
        if request(92) != 0 {
            return Err(8);
        }
        for b in [op, dev, bits, 0].into_iter().chain(addr).chain(gw) {
            for n in [b >> 4, b & 15] {
                if request(144 + n as u64) != 0 {
                    return Err(8);
                }
            }
        }
        match request(93) {
            0 => Ok(()),
            n => Err(n.unsigned_abs()),
        }
    }
}
pub fn sample(i: u64, k: u64) -> u64 {
    if i > 1 || k >= 37 {
        return 0;
    }
    request(181 + i * 37 + k).max(0) as u64
}
pub fn devices() -> u64 {
    match request(180) {
        n @ 1..=3 => n as u64,
        _ => 0,
    }
}
pub const NAMES: [&str; 2] = ["eth0", "wlan0"];
pub struct Text<'a>(pub &'a mut [u8], pub usize);
impl core::fmt::Write for Text<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let n = self.1 + s.len();
        self.0
            .get_mut(self.1..n)
            .ok_or(core::fmt::Error)?
            .copy_from_slice(s.as_bytes());
        self.1 = n;
        Ok(())
    }
}
pub fn render(i: u64, what: &str, buf: &mut [u8]) -> usize {
    use core::{fmt::Write, net::Ipv4Addr};
    let mut w = Text(buf, 0);
    let ip = |v: u64| Ipv4Addr::from(v as u32);
    let r = |k| sample(i, k);
    let name = NAMES[i as usize];
    match what {
        "link" => {
            let _ = writeln!(w, "{name} {:012x} rx {} tx {}", r(4), r(2), r(3));
        }
        "addr" => {
            let a = r(0);
            let _ = writeln!(w, "{name} {}/{}", ip(a), a >> 32);
        }
        "route" => {
            let a = r(0);
            if a != 0 {
                let b = a >> 32;
                let _ = writeln!(
                    w,
                    "{}/{} dev {}",
                    ip(a & (u32::MAX.checked_shl(32 - b as u32).unwrap_or(0) as u64)),
                    b,
                    name
                );
            }
            let g = r(1);
            if g != 0 {
                let _ = writeln!(w, "default via {} dev {} dhcp", ip(g), name);
            }
            for k in 0..8 {
                let v = r(5 + k);
                if v != 0 {
                    let _ = writeln!(
                        w,
                        "{}/{} via {} dev {}",
                        ip(v),
                        (v >> 32) & 255,
                        ip(r(13 + k)),
                        name
                    );
                }
            }
        }
        "neigh" => {
            for k in 0..8 {
                let v = r(21 + k);
                if v != 0 {
                    let _ = writeln!(w, "{} dev {} {:012x}", ip(v), name, r(29 + k));
                }
            }
        }
        _ => {}
    }
    w.1
}
