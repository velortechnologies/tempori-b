use super::*;
#[path = "../lease.rs"]
mod lease;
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
fn input(
    ip: [u8; 4],
    mac: [u8; 6],
    f: &[u8],
    out: &mut [u8],
    server: &mut tempori::socket::Server,
    neigh: &mut neighbor::Neighbor,
) -> usize {
    if f.len() < 42 || f[6] & 1 != 0 || f[6..12] == mac {
        return 0;
    }
    if neigh.reply(ip, mac, f) {
        return 0;
    }
    if f[12..14] == [8, 0] {
        return ether::ipv4::local(ip, mac, f, out, |addr, port, dst, data| {
            if server.deliver(dst, (addr, port), data).is_ok() {
                neigh.learn(addr, f[6..12].try_into().unwrap())
            }
        });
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
    let client = recv(0, u64::MAX)?;
    let app = recv(0, u64::MAX)?;
    let mut server = tempori::socket::Server::grant(app, [0; 4])?;
    let mut neigh = neighbor::Neighbor::default();
    let pool = Handle::from_token(recv(peer, u64::MAX)?)?;
    let p = pool.map(Access::ReadWrite)?;
    let link = unsafe { Link::new(p) };
    let mut mac = [0; 6];
    unsafe { core::ptr::copy_nonoverlapping(p.add(1024), mac.as_mut_ptr(), 6) }
    let h = tempori::shm::create(1)?;
    let page = h.map(Access::ReadWrite)?;
    unsafe { core::ptr::copy_nonoverlapping(mac.as_ptr(), page, 6) }
    h.send_to(client, Access::ReadWrite)?;
    // The grant occupies the only outgoing IPC slot until consumed.
    if recv(client, now() + 500_000_000)? != lease::READY {
        return Err(87);
    }
    write(b"netd: dhcpd ready\n");
    let mut bound = None;
    let mut expires = 0;
    let mut refresh = 0;
    let mut active = true;
    let mut acquiring = false;
    let mut size = 0;
    let mut packet = [0; MAX];
    let out = unsafe { core::slice::from_raw_parts_mut(link.slot(true, 0).add(HEAD), MAX) };
    let mut count = 0;
    loop {
        let t = now();
        if t >= expires {
            bound = None
        }
        if active && size == 0 && (acquiring || t >= refresh) {
            let cmd = if !acquiring {
                acquiring = true;
                lease::RESET
            } else if lease::inbound(&packet[..count]) {
                unsafe {
                    core::ptr::copy_nonoverlapping(packet.as_ptr(), page.add(lease::FRAME), count)
                }
                count as u64
            } else {
                0
            };
            match send(client, cmd).and_then(|_| recv(client, now() + 100_000_000)) {
                Ok(0) => (),
                Ok(4096) => {
                    bound = None;
                    acquiring = false;
                    refresh = now() + 1_000_000_000;
                }
                Ok(342) => {
                    unsafe {
                        core::ptr::copy_nonoverlapping(
                            page.add(lease::FRAME),
                            out.as_mut_ptr(),
                            342,
                        )
                    }
                    if lease::outbound(&out[..342], mac) {
                        size = 342
                    } else {
                        active = false
                    }
                }
                Ok(v) => {
                    if let Some((ip, secs)) = lease::unpack(v) {
                        bound = Some(ip);
                        acquiring = false;
                        expires = t + secs as u64 * 1_000_000_000;
                        refresh = t + secs as u64 * 900_000_000;
                        show(ip)
                    } else {
                        active = false
                    }
                }
                Err(_) => {
                    active = false;
                    write(b"netd: DHCP offline\n")
                }
            }
        }
        server.configure(bound.unwrap_or([0; 4]));
        if bound.is_none() {
            server.discard();
            neigh = neighbor::Neighbor::default();
        } else if size == 0
            && let Some(ip) = bound
        {
            size = neigh.tx(&mut server, ip, mac, out)
        }
        link.push(true, 0, size)?;
        send(peer, 1)?;
        let until = now() + 60_000_000_000;
        loop {
            let bits = wait_any([Some(peer), Some(app)], 0, Interrupt::None, until)?;
            if bits & CLOSED != 0 {
                return Err(1);
            }
            if bits & SECOND != 0 {
                let _ = recv(app, 0);
                if bits & FIRST == 0 {
                    signal(peer, 2)?;
                }
            }
            if bits & FIRST != 0 {
                break;
            }
        }
        match recv(peer, until)? {
            1 => (),
            2 => {
                bound = None;
                size = 0;
                count = 0;
                expires = 0;
                refresh = 0;
                acquiring = false;
                continue;
            }
            _ => return Err(86),
        }
        let (id, n) = link.pop(false)?;
        unsafe {
            core::ptr::copy_nonoverlapping(link.slot(false, id).add(HEAD), packet.as_mut_ptr(), n)
        }
        count = n;
        size = if let Some(ip) = bound
            && now() < expires
        {
            input(ip, mac, &packet[..n], out, &mut server, &mut neigh)
        } else {
            0
        };
    }
}
