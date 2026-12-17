use super::{dhcp::*, *};
fn show(ip: [u8; 4]) {
    let mut b = *b"netd: DHCP 000.000.000.000\n";
    for (i, v) in ip.into_iter().enumerate() {
        let j = 11 + i * 4;
        b[j] = 48 + v / 100;
        b[j + 1] = 48 + v / 10 % 10;
        b[j + 2] = 48 + v % 10
    }
    write(&b)
}
fn input(ip: [u8; 4], mac: [u8; 6], f: &[u8], out: &mut [u8]) -> usize {
    if f.len() < 42 || f[6] & 1 != 0 || f[6..12] == mac {
        return 0;
    }
    if f[12..14] == [8, 0] && f[23] == 1 {
        return ether::ipv4::local(ip, mac, f, out, |_, _, _| {});
    }
    if (f[..6] != mac && f[..6] != [255; 6])
        || f[12..22] != [8, 6, 0, 1, 8, 0, 6, 4, 0, 1]
        || f[22..28] != f[6..12]
        || f[38..42] != ip
    {
        return 0;
    }
    out[..60].fill(0);
    out[..6].copy_from_slice(&f[6..12]);
    out[6..12].copy_from_slice(&mac);
    out[12..21].copy_from_slice(&f[12..21]);
    out[21] = 2;
    out[22..28].copy_from_slice(&mac);
    out[28..32].copy_from_slice(&ip);
    out[32..42].copy_from_slice(&f[22..32]);
    60
}
pub fn run(peer: u64) -> Result<(), u64> {
    let pool = Handle::from_token(recv(peer, u64::MAX)?)?;
    let p = pool.map(Access::ReadWrite)?;
    let link = unsafe { Link::new(p) };
    let mut mac = [0; 6];
    unsafe { core::ptr::copy_nonoverlapping(p.add(1024), mac.as_mut_ptr(), 6) }
    let mut x = (now() as u32).to_be_bytes();
    let mut offer: Option<Offer> = None;
    let mut bound = None;
    let mut next = 0;
    let mut tries = 0;
    let out = unsafe { core::slice::from_raw_parts_mut(link.slot(true, 0).add(HEAD), MAX) };
    let mut size = 0;
    loop {
        if now() >= next {
            if bound.take().is_some() {
                offer = None;
                tries = 0;
                x = (now() as u32).to_be_bytes();
            }
            if tries >= 5 {
                return Err(84);
            }
            size = request(out, mac, x, offer);
            next = now() + 4_000_000_000;
            tries += 1;
            write(b"netd: DHCP tx\n");
        }
        link.push(true, 0, size)?;
        send(peer, 1)?;
        match recv(peer, now() + 60_000_000_000)? {
            1 => (),
            2 => {
                bound = None;
                offer = None;
                size = 0;
                tries = 0;
                next = 0;
                x = (now() as u32).to_be_bytes();
                continue;
            }
            _ => return Err(86),
        }
        let (id, n) = link.pop(false)?;
        let f = unsafe { core::slice::from_raw_parts(link.slot(false, id).add(HEAD), n) };
        size = 0;
        if let Some(ip) = bound {
            size = input(ip, mac, f, out)
        } else if let Some((k, o)) = reply(f, mac, x) {
            match (k, offer) {
                (2, None) if o.ip[0] > 0 && o.ip[0] < 224 => {
                    offer = Some(o);
                    tries = 0;
                    next = 0;
                }
                (5, Some(a))
                    if o.server == a.server
                        && o.ip == a.ip
                        && o.seconds >= 10
                        && o.mask == [255, 255, 255, 0]
                        && !matches!(o.ip[3], 0 | 255) =>
                {
                    bound = Some(o.ip);
                    next = now() + u64::from(o.seconds) * 900_000_000;
                    show(o.ip);
                }
                (6, Some(a)) if o.server == a.server => return Err(85),
                _ => {}
            }
        }
    }
}
