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
    pub bound: Option<Address>,
    expires: u64,
    refresh: u64,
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
            bound: None,
            expires: 0,
            refresh: 0,
            active: true,
            acquiring: false,
        })
    }
    pub fn reset(&mut self) {
        self.bound = None;
        self.expires = 0;
        self.refresh = 0;
        self.acquiring = false
    }
    pub fn step(&mut self, mac: [u8; 6], packet: &[u8], out: &mut [u8]) -> usize {
        let Self {
            client,
            page,
            mut bound,
            mut expires,
            mut refresh,
            mut active,
            mut acquiring,
        } = *self;
        let count = packet.len();
        let mut size = 0;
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
                        let opts =
                            unsafe { core::ptr::read_unaligned(page.add(8).cast::<[u8; 8]>()) };
                        let m = u32::from_be_bytes(opts[..4].try_into().unwrap());
                        let bits = m.leading_ones() as u8;
                        let a = Address {
                            ip,
                            bits,
                            gw: opts[4..].try_into().unwrap(),
                        };
                        if m != mask(bits) || !a.valid() {
                            self.active = false;
                            return 0;
                        }
                        bound = Some(a);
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

        self.bound = bound;
        self.expires = expires;
        self.refresh = refresh;
        self.active = active;
        self.acquiring = acquiring;
        size
    }
}
