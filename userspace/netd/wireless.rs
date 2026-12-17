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
pub struct Dhcp {
    client: Pid,
    page: *mut u8,
    pub dns: Ip,
    pub bound: Option<Address>,
    expires: u64,
    refresh: u64,
    rebind: u64,
    server: [u8; 4],
    peer: [u8; 6],
    started: u64,
    active: bool,
    acquiring: bool,
}
impl Dhcp {
    pub fn new(client: Pid, mac: [u8; 6]) -> Result<Self, u64> {
        let h = tempori::shm::create(1)?;
        let page = h.map(Access::ReadWrite)?;
        unsafe { core::ptr::copy_nonoverlapping(mac.as_ptr(), page, 6) }
        h.send_to(client, Access::ReadWrite)?;
        // The grant occupies the only outgoing IPC slot until consumed.
        if recv(client, now() + 500_000_000)? != lease::READY {
            return Err(87);
        }
        write(b"netd: dhcpd ready\n");
        Ok(Self {
            client,
            page,
            dns: ZERO,
            bound: None,
            expires: 0,
            refresh: 0,
            rebind: 0,
            server: [0; 4],
            peer: [0; 6],
            started: 0,
            active: true,
            acquiring: false,
        })
    }
    pub fn reset(&mut self) {
        self.dns = ZERO;
        self.bound = None;
        self.expires = 0;
        self.refresh = 0;
        self.acquiring = false
    }
    pub fn step(&mut self, mac: [u8; 6], packet: &[u8], out: &mut [u8]) -> usize {
        let t = now();
        if self.bound.is_some() && t >= self.expires {
            self.reset();
        }
        if !self.active {
            return 0;
        }
        let mut target = None;
        let cmd = if t >= self.refresh && self.bound.is_some() {
            let a = self.bound.unwrap();
            let broadcast = t >= self.rebind;
            let boundary = if broadcast { self.expires } else { self.rebind };
            self.refresh = lease::retry(t, boundary);
            self.acquiring = true;
            target = Some(if broadcast {
                (a.ip, [255; 4], [255; 6])
            } else {
                (a.ip, self.server, self.peer)
            });
            if broadcast {
                lease::REBIND
            } else {
                lease::RENEW
            }
        } else if !self.acquiring {
            if t < self.refresh {
                return 0;
            }
            self.acquiring = true;
            lease::RESET
        } else if packet.len() <= 1514 && lease::inbound(packet) {
            unsafe {
                core::ptr::copy_nonoverlapping(
                    packet.as_ptr(),
                    self.page.add(lease::FRAME),
                    packet.len(),
                )
            }
            packet.len() as u64
        } else if self.bound.is_some() {
            return 0;
        } else {
            0
        };
        match send(self.client, cmd).and_then(|_| recv(self.client, now() + 100_000_000)) {
            Ok(0) => (),
            Ok(4096) => {
                self.reset();
                self.refresh = t + lease::SECOND;
            }
            Ok(342) => {
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        self.page.add(lease::FRAME),
                        out.as_mut_ptr(),
                        342,
                    )
                }
                if lease::outbound(&out[..342], mac, target) {
                    if out[284] == 3 {
                        self.started = t;
                    }
                    return 342;
                }
                self.active = false;
            }
            Ok(v) => {
                let Some((ip, secs)) = lease::unpack(v) else {
                    self.active = false;
                    return 0;
                };
                let (opts, t1, t2, server, peer) = unsafe {
                    let meta = self.page.add(lease::META);
                    (
                        core::ptr::read_unaligned(self.page.add(8).cast::<[u8; 8]>()),
                        core::ptr::read_unaligned(meta.cast::<u32>()),
                        core::ptr::read_unaligned(meta.add(4).cast::<u32>()),
                        core::ptr::read_unaligned(meta.add(8).cast::<[u8; 4]>()),
                        core::ptr::read_unaligned(meta.add(12).cast::<[u8; 6]>()),
                    )
                };
                let m = u32::from_be_bytes(opts[..4].try_into().unwrap());
                let bits = m.leading_ones() as u8;
                let a = Address {
                    ip,
                    bits,
                    gw: opts[4..].try_into().unwrap(),
                };
                if m != mask(bits)
                    || !a.valid()
                    || !matches!(server[0],1..=126|128..=223)
                    || peer[0] & 1 != 0
                    || peer == [0; 6]
                {
                    self.reset();
                    self.refresh = t + lease::SECOND;
                    return 0;
                }
                let (renew, rebind, end) = lease::times(secs, t1, t2);
                self.expires = self.started.saturating_add(end);
                if self.expires <= t {
                    self.reset();
                    return 0;
                }
                self.refresh = self.started.saturating_add(renew);
                self.rebind = self.started.saturating_add(rebind);
                self.server = server;
                self.peer = peer;
                self.dns = unsafe {
                    core::ptr::read_unaligned(self.page.add(lease::META + 18).cast::<Ip>())
                };
                self.bound = Some(a);
                self.acquiring = false;
                show(ip)
            }
            Err(_) => {
                self.active = false;
                write(b"netd: DHCP offline\n")
            }
        }
        0
    }
}
