//! Single-link IPv4 /24 endpoint. Input is an Ethernet frame without FCS.
use super::{IP, Mac, valid};

#[path = "udp.rs"]
pub mod udp;

pub fn checksum(bytes: &[u8]) -> u16 {
    finish(sum(bytes))
}
fn sum(bytes: &[u8]) -> u32 {
    // At most 1500 bytes; the unfolded sum fits in u32.
    let mut pairs = bytes.chunks_exact(2);
    let mut sum: u32 = pairs
        .by_ref()
        .map(|p| u16::from_be_bytes([p[0], p[1]]) as u32)
        .sum();
    if let [tail] = pairs.remainder() {
        sum += (*tail as u32) << 8;
    }
    sum
}
fn finish(mut sum: u32) -> u16 {
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

#[cfg(test)]
fn echo(mac: Mac, f: &[u8], out: &mut [u8]) -> usize {
    dispatch(mac, f, out, |_, _, _, _| {})
}

pub fn outgoing(
    mac: Mac,
    gw: Mac,
    (local, src): ([u8; 4], u16),
    (remote, port): ([u8; 4], u16),
    data: &[u8],
    out: &mut [u8],
) -> usize {
    let Some(body) = out.get_mut(34..) else {
        return 0;
    };
    let Some(n) = udp::encode(
        local,
        remote,
        udp::Datagram {
            src,
            dst: port,
            payload: data,
        },
        body,
    ) else {
        return 0;
    };
    let end = 34 + n;
    if out.len() < end.max(60) {
        return 0;
    }
    out[..6].copy_from_slice(&gw);
    out[6..12].copy_from_slice(&mac);
    out[12..14].copy_from_slice(&[8, 0]);
    let len = ((20 + n) as u16).to_be_bytes();
    let ip = &mut out[14..34];
    ip[..12].copy_from_slice(&[0x45, 0, len[0], len[1], 0, 0, 0x40, 0, 64, 17, 0, 0]);
    ip[12..16].copy_from_slice(&local);
    ip[16..20].copy_from_slice(&remote);
    let c = checksum(ip);
    ip[10..12].copy_from_slice(&c.to_be_bytes());
    out[end..end.max(60)].fill(0);
    end.max(60)
}

pub(super) fn dispatch(
    mac: Mac,
    f: &[u8],
    out: &mut [u8],
    deliver: impl FnMut([u8; 4], u16, u16, &[u8]),
) -> usize {
    local(
        IP,
        mac,
        f,
        out,
        |peer| peer[..3] == IP[..3] && !matches!(peer[3], 0 | 255),
        deliver,
    )
}
pub(crate) fn local(
    ip: [u8; 4],
    mac: Mac,
    f: &[u8],
    out: &mut [u8],
    allowed: impl FnOnce([u8; 4]) -> bool,
    mut deliver: impl FnMut([u8; 4], u16, u16, &[u8]),
) -> usize {
    if !(42..=1514).contains(&f.len()) || f[..6] != mac {
        return 0;
    }
    let peer: Mac = f[6..12].try_into().unwrap();
    let h = &f[14..34];
    let len = u16::from_be_bytes([h[2], h[3]]) as usize;
    let end = 14 + len;
    let wire = end.max(60);
    if !valid(peer)
        || peer == mac
        || h[0] != 0x45
        || len < 28
        || end > f.len()
        || wire > out.len()
        || h[8] == 0
        || !matches!(h[9], 1 | 17)
        || u16::from_be_bytes([h[6], h[7]]) & !0x4000 != 0
        || h[16..20] != ip
        || !allowed(h[12..16].try_into().unwrap())
        || h[12..16] == ip
        || checksum(h) != 0
    {
        return 0;
    }
    let msg = &f[34..end];
    if h[9] == 17 {
        let addr = [h[12], h[13], h[14], h[15]];
        let Some(req) = udp::parse(ip, addr, msg) else {
            return 0;
        };
        if req.dst != udp::ECHO {
            if req.src != 0 {
                deliver(addr, req.src, req.dst, req.payload);
            }
            return 0;
        }
        if req.dst != udp::ECHO || req.src == 0 || req.src == udp::ECHO {
            return 0;
        }
        let reply = udp::Datagram {
            src: req.dst,
            dst: req.src,
            payload: req.payload,
        };
        if udp::encode(ip, addr, reply, &mut out[34..end]).is_none() {
            return 0;
        }
    } else {
        if msg[..2] != [8, 0] || checksum(msg) != 0 {
            return 0;
        }

        out[34..38].fill(0);
        out[38..end].copy_from_slice(&msg[4..]);
        let c = checksum(&out[34..end]);
        out[36..38].copy_from_slice(&c.to_be_bytes());
    }
    out[..6].copy_from_slice(&peer);
    out[6..12].copy_from_slice(&mac);
    out[12..14].copy_from_slice(&[8, 0]);
    let local_ip = ip;
    let ip = &mut out[14..34];
    ip[..12].copy_from_slice(&[0x45, 0, h[2], h[3], 0, 0, 0x40, 0, 64, h[9], 0, 0]);
    ip[12..16].copy_from_slice(&local_ip);
    ip[16..20].copy_from_slice(&h[12..16]);
    let c = checksum(ip);
    ip[10..12].copy_from_slice(&c.to_be_bytes());
    out[end..wire].fill(0);
    wire
}

#[cfg(test)]
mod tests {
    use super::*;
    const ME: Mac = [2, 3, 4, 5, 6, 7];
    fn packet() -> [u8; 61] {
        let mut f = [0; 61];
        f[..6].copy_from_slice(&ME);
        f[6] = 4;
        f[12..24].copy_from_slice(&[8, 0, 0x45, 0, 0, 47, 0, 1, 0, 0, 1, 1]);
        f[26..30].copy_from_slice(&[10, 0, 2, 2]);
        f[30..34].copy_from_slice(&IP);
        f[34] = 8;
        f[60] = 17;
        let ip = checksum(&f[14..34]);
        f[24..26].copy_from_slice(&ip.to_be_bytes());
        let icmp = checksum(&f[34..]);
        f[36..38].copy_from_slice(&icmp.to_be_bytes());
        f
    }
    #[test]
    fn bounds() {
        let f = packet();
        let mut out = [99; 61];
        for i in 0..61 {
            assert_eq!(echo(ME, &f[..i], &mut out), 0);
            assert_eq!(echo(ME, &f, &mut out[..i]), 0);
        }
        assert_eq!(out, [99; 61]);
        assert_eq!(echo(ME, &f, &mut out), 61);
        assert_eq!(out[60], 17);
        assert_eq!(checksum(&out[14..34]), 0);
        assert_eq!(checksum(&out[34..]), 0);
    }
    #[test]
    fn corrupt() {
        for i in 14..61 {
            let mut f = packet();
            f[i] ^= 1;
            assert_eq!(echo(ME, &f, &mut [0; 61]), 0);
        }
    }
}
