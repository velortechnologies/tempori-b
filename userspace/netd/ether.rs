//! Ethernet II with ARP and local ICMP and UDP Echo. No VLAN, FCS or routing.
#[path = "ipv4.rs"]
pub mod ipv4;
pub type Mac = [u8; 6];
pub type Ip = [u8; 4];
#[cfg(pi_lab)]
pub const IP: Ip = [198, 18, 0, 15];
#[cfg(not(pi_lab))]
pub const IP: Ip = [10, 0, 2, 15];
#[cfg(pi_lab)]
pub const GATEWAY: Ip = [198, 18, 0, 2];
#[cfg(not(pi_lab))]
pub const GATEWAY: Ip = [10, 0, 2, 2];
#[cfg(pi_lab)]
pub const LAB_PEER: Mac = [2, 0x54, 0x42, 4, 0, 2];
const BCAST: Mac = [255; 6];
fn valid(m: Mac) -> bool {
    m[0] & 1 == 0 && m != [0; 6]
}
pub struct Interface {
    pub mac: Mac,
    pub gateway: Option<Mac>,
}
fn encode(out: &mut [u8], mac: Mac, peer: Mac, ip: Ip, op: u8) -> usize {
    if out.len() < 60 {
        return 0;
    }
    out[..60].fill(0);
    out[..6].copy_from_slice(&peer);
    out[6..12].copy_from_slice(&mac);
    out[12..22].copy_from_slice(&[8, 6, 0, 1, 8, 0, 6, 4, 0, op]);
    out[22..28].copy_from_slice(&mac);
    out[28..32].copy_from_slice(&IP);
    if op == 2 {
        out[32..38].copy_from_slice(&peer)
    }
    out[38..42].copy_from_slice(&ip);
    60
}
impl Interface {
    pub fn request(&self, out: &mut [u8]) -> usize {
        #[cfg(pi_lab)]
        let dst = LAB_PEER;
        #[cfg(not(pi_lab))]
        let dst = BCAST;
        encode(out, self.mac, dst, GATEWAY, 1)
    }
    #[cfg(test)]
    pub fn input(&mut self, f: &[u8], out: &mut [u8]) -> usize {
        self.dispatch(f, out, |_, _, _, _| {})
    }
    pub fn dispatch(
        &mut self,
        f: &[u8],
        out: &mut [u8],
        deliver: impl FnMut(Ip, u16, u16, &[u8]),
    ) -> usize {
        #[cfg(pi_lab)]
        if f.get(6..12) != Some(LAB_PEER.as_slice()) || f.get(..6) != Some(self.mac.as_slice()) {
            return 0;
        }
        if f.get(12..14) == Some(&[8, 0]) {
            return ipv4::dispatch(self.mac, f, out, deliver);
        }
        if !(42..=1514).contains(&f.len())
            || (f[..6] != self.mac && f[..6] != BCAST)
            || f[12..21] != [8, 6, 0, 1, 8, 0, 6, 4, 0]
            || f[38..42] != IP
        {
            return 0;
        }
        let src: Mac = f[6..12].try_into().unwrap();
        let ip: Ip = f[28..32].try_into().unwrap();
        if !valid(src) || src == self.mac || f[22..28] != src || ip == IP || ip[0] >= 224 {
            return 0;
        }
        match f[21] {
            1 => encode(out, self.mac, src, ip, 2),
            2 if f[..6] == self.mac && f[32..38] == self.mac && ip == GATEWAY => {
                self.gateway = Some(src);
                0
            }
            _ => 0,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    const ME: Mac = [2, 2, 2, 2, 2, 2];
    const PEER: Mac = [4, 3, 2, 1, 0, 9];
    fn packet() -> (Interface, [u8; 60]) {
        let mut f = [0; 60];
        encode(&mut f, PEER, BCAST, IP, 1);
        f[28..32].copy_from_slice(&GATEWAY);
        (
            Interface {
                mac: ME,
                gateway: None,
            },
            f,
        )
    }
    #[test]
    fn reject() {
        let (mut n, f) = packet();
        for l in 0..42 {
            assert_eq!(n.input(&f[..l], &mut [0; 60]), 0)
        }
        for i in [0, 6, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 38, 41] {
            let mut bad = f;
            bad[i] ^= 7;
            assert_eq!(n.input(&bad, &mut [0; 60]), 0)
        }
        assert_eq!(n.input(&f, &mut [0; 59]), 0);
    }
    #[test]
    fn reply() {
        let (mut n, f) = packet();
        let mut out = [99; 60];
        assert_eq!(n.input(&f, &mut out), 60);
        assert_eq!(out[..6], PEER);
        assert_eq!(out[6..12], ME);
        assert_eq!(out[21], 2);
        assert_eq!(out[38..42], GATEWAY);
        assert_eq!(out[42..], [0; 18])
    }
    #[test]
    fn learn_only_addressed_gateway() {
        let (mut n, mut f) = packet();
        f[21] = 2;
        n.input(&f, &mut [0; 60]);
        assert_eq!(n.gateway, None);
        f[..6].copy_from_slice(&ME);
        f[32..38].copy_from_slice(&ME);
        assert_eq!(n.input(&f, &mut [0; 60]), 0);
        assert_eq!(n.gateway, Some(PEER))
    }
}
