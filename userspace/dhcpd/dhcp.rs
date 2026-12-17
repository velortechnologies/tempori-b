//! IPv4 DHCP bootstrap for the Wi-Fi bench. No routing or persistent leases.
type Ip = [u8; 4];
type Mac = [u8; 6];
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Offer {
    pub ip: Ip,
    pub server: Ip,
    pub dns: Ip,
    pub seconds: u32,
    pub t1: u32,
    pub t2: u32,
    pub mask: Ip,
    pub gateway: Ip,
}
pub fn checksum(p: &[u8]) -> u16 {
    let mut s = 0u32;
    for b in p.chunks(2) {
        s += u16::from_be_bytes([b[0], b.get(1).copied().unwrap_or(0)]) as u32;
    }
    while s > 65535 {
        s = (s & 65535) + (s >> 16)
    }
    !(s as u16)
}
pub fn request(f: &mut [u8], m: Mac, x: [u8; 4], offer: Option<Offer>) -> usize {
    let f = &mut f[..342];
    f.fill(0);
    f[..6].fill(255);
    f[6..12].copy_from_slice(&m);
    f[12..16].copy_from_slice(&[8, 0, 69, 0]);
    f[16..18].copy_from_slice(&328u16.to_be_bytes());
    f[22] = 64;
    f[23] = 17;
    f[30..34].fill(255);
    let c = checksum(&f[14..34]);
    f[24..26].copy_from_slice(&c.to_be_bytes());
    f[34..40].copy_from_slice(&[0, 68, 0, 67, 1, 52]);
    let b = &mut f[42..];
    b[..3].copy_from_slice(&[1, 1, 6]);
    b[4..8].copy_from_slice(&x);
    b[10] = 128;
    b[28..34].copy_from_slice(&m);
    b[236..243].copy_from_slice(&[99, 130, 83, 99, 53, 1, if offer.is_some() { 3 } else { 1 }]);
    let mut i = 243;
    if let Some(o) = offer {
        for (k, v) in [(50, o.ip), (54, o.server)] {
            b[i] = k;
            b[i + 1] = 4;
            b[i + 2..i + 6].copy_from_slice(&v);
            i += 6;
        }
    }
    b[i..i + 9].copy_from_slice(&[55, 6, 1, 3, 6, 51, 58, 59, 255]);
    342
}
pub fn reply(f: &[u8], m: Mac, x: Ip) -> Option<(u8, Offer)> {
    if f.len() < 282
        || (f[..6] != m && f[..6] != [255; 6])
        || f[12..15] != [8, 0, 69]
        || f[23] != 17
        || f[20] & 0x3f != 0
        || f[21] != 0
        || checksum(&f[14..34]) != 0
        || f[34..38] != [0, 67, 0, 68]
    {
        return None;
    }
    let n = u16::from_be_bytes([f[38], f[39]]) as usize;
    if n + 20 != u16::from_be_bytes([f[16], f[17]]) as usize {
        return None;
    }
    let b = f.get(42..34 + n)?;
    if b.len() < 240
        || b[..3] != [2, 1, 6]
        || b[4..8] != x
        || b[28..34] != m
        || b[236..240] != [99, 130, 83, 99]
    {
        return None;
    }
    if f[40..42] != [0, 0] {
        let mut pseudo = [0; 12];
        pseudo[..8].copy_from_slice(&f[26..34]);
        pseudo[9] = 17;
        pseudo[10..].copy_from_slice(&f[38..40]);
        if checksum(&pseudo) as u32 + checksum(&f[34..34 + n]) as u32 != 65535 {
            return None;
        }
    }
    let mut o = Offer {
        ip: b[16..20].try_into().ok()?,
        server: [0; 4],
        dns: [0; 4],
        seconds: 0,
        t1: 0,
        t2: 0,
        mask: [0; 4],
        gateway: [0; 4],
    };
    let mut k = 0;
    let mut p = &b[240..];
    loop {
        let (&t, rest) = p.split_first()?;
        p = rest;
        if t == 255 {
            break;
        }
        if t == 0 {
            continue;
        }
        let len = *p.first()? as usize;
        let v = p.get(1..1 + len)?;
        p = &p[1 + len..];
        match t {
            53 if len == 1 => k = v[0],
            54 => o.server = v.try_into().ok()?,
            3 if len >= 4 && len % 4 == 0 => o.gateway = v[..4].try_into().ok()?,
            3 => return None,
            1 => o.mask = v.try_into().ok()?,
            6 if len >= 4 && len % 4 == 0 => o.dns = v[..4].try_into().ok()?,
            58 => o.t1 = u32::from_be_bytes(v.try_into().ok()?),
            59 => o.t2 = u32::from_be_bytes(v.try_into().ok()?),
            51 => o.seconds = u32::from_be_bytes(v.try_into().ok()?),
            _ => {}
        }
    }
    if o.server == [0; 4] || !matches!(k, 2 | 5 | 6) {
        return None;
    }
    Some((k, o))
}
#[cfg(test)]
#[test]
fn handshake() {
    let mut f = [0; 342];
    let m = [2; 6];
    let x = [4; 4];
    request(&mut f, m, x, None);
    assert_eq!(checksum(&f[14..34]), 0);
    f[34..38].copy_from_slice(&[0, 67, 0, 68]);
    f[42] = 2;
    f[58..62].copy_from_slice(&[10, 0, 0, 1]);
    f[282..304].copy_from_slice(&[
        53, 1, 2, 54, 4, 10, 0, 0, 254, 1, 4, 255, 255, 254, 0, 3, 4, 10, 0, 1, 1, 255,
    ]);
    let (kind, o) = reply(&f, m, x).unwrap();
    assert_eq!(kind, 2);
    assert_eq!(o.gateway, [10, 0, 1, 1]);
    assert_eq!(o.mask, [255, 255, 254, 0]);
    for i in 0..342 {
        assert!(reply(&f[..i], m, x).is_none())
    }
    assert!(reply(&f, m, [1; 4]).is_none());
    assert!(reply(&f, [3; 6], x).is_none());
    f[286] = 255;
    assert!(reply(&f, m, x).is_none());
    request(&mut f, m, x, Some(o));
    assert_eq!(f[284], 3);
    assert_eq!(&f[287..291], &o.ip)
}

pub fn renew(f: &mut [u8], mac: Mac, xid: Ip, offer: Offer, peer: Mac, broadcast: bool) -> usize {
    let n = request(f, mac, xid, None);
    f[284] = 3;
    f[52] = 0;
    f[54..58].copy_from_slice(&offer.ip);
    f[26..30].copy_from_slice(&offer.ip);
    if !broadcast {
        f[..6].copy_from_slice(&peer);
        f[30..34].copy_from_slice(&offer.server);
    }
    f[24..26].fill(0);
    let sum = checksum(&f[14..34]);
    f[24..26].copy_from_slice(&sum.to_be_bytes());
    n
}
