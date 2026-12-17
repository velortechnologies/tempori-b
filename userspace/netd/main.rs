#![no_std]
#![no_main]
mod clients;
mod ether;
mod neighbor;
mod routes;
mod tcp;
mod tools;
mod wireless;
use routes::*;
use tempori::{
    dynamic::*,
    exit,
    link::{HEAD, Link, MAX},
    process::*,
    shm::{Access, Handle},
    write,
};
#[derive(Default)]
struct Nic {
    verbose: bool,
    pid: Pid,
    link: Option<Link>,
    mac: [u8; 6],
    arp: neighbor::Neighbor,
    owner: usize,
    cursor: usize,
    rx: u64,
    tx: u64,
}
impl Nic {
    fn attach(&mut self, token: u64) -> Result<(), u64> {
        let h = Handle::from_token(token)?;
        if h.pages()? != 9 {
            return Err(3);
        }
        let p = h.map(Access::ReadWrite)?;
        self.link = Some(unsafe { Link::new(p) });
        unsafe { core::ptr::copy_nonoverlapping(p.add(1024), self.mac.as_mut_ptr(), 6) }
        Ok(())
    }
    fn send(&mut self, id: usize, n: usize, status: u64) -> Result<(), u64> {
        if n > 0 {
            self.tx += 1
        }
        self.link.as_ref().unwrap().push(true, id, n)?;
        send(self.pid, status)?;
        Ok(())
    }
    fn input(
        &mut self,
        i: usize,
        t: &Table,
        c: &mut clients::Clients,
        job: &mut tools::Job,
        tcp: &mut tcp::Pool,
        f: &[u8],
        out: &mut [u8],
    ) -> usize {
        let local = t.addr[i].ip;
        if local == ZERO
            || f.len() < 42
            || f[6] & 1 != 0
            || f[6..12] == self.mac
            || f[6..12] == [0; 6]
        {
            return 0;
        }
        #[cfg(pi_lab)]
        if i == 0 && (f[6..12] != ether::LAB_PEER || f[..6] != self.mac) {
            return 0;
        }
        self.rx += 1;
        if job.input(i, self.mac, f) || tcp.input(i, self.mac, f, t) {
            return 0;
        }
        if f[12..14] == [8, 0] {
            return ether::ipv4::local(
                local,
                self.mac,
                f,
                out,
                |src| t.lookup(src, local).is_some(),
                |ip, p, d, b| {
                    if c.deliver(local, d, (ip, p), b) && t.addr[i].host(ip) {
                        self.arp.learn(ip, f[6..12].try_into().unwrap())
                    }
                },
            );
        }
        if self.arp.reply(local, self.mac, f) {
            let _ = signal(self.pid, 2);
            return 0;
        }
        if (f[..6] != self.mac && f[..6] != [255; 6])
            || f[12..21] != [8, 6, 0, 1, 8, 0, 6, 4, 0]
            || f[22..28] != f[6..12]
            || f[38..42] != local
            || f[28..32] == local
        {
            return 0;
        }
        if f[21] == 2
            && i == 0
            && f[..6] == self.mac
            && f[32..38] == self.mac
            && f[28..32] == ether::GATEWAY
            && t.addr[i].host(ether::GATEWAY)
        {
            self.arp.learn(ether::GATEWAY, f[6..12].try_into().unwrap());
            if !cfg!(pi_lab) && self.verbose {
                write(b"netd: gateway ARP learned\n");
            }
            let _ = signal(self.pid, 2);
        }
        if f[21] != 1 {
            return 0;
        }
        out[..60].fill(0);
        out[..6].copy_from_slice(&f[6..12]);
        out[6..12].copy_from_slice(&self.mac);
        out[12..21].copy_from_slice(&f[12..21]);
        out[21] = 2;
        out[22..28].copy_from_slice(&self.mac);
        out[28..32].copy_from_slice(&local);
        out[32..42].copy_from_slice(&f[22..32]);
        60
    }
    fn output(&mut self, i: usize, t: &Table, c: &mut clients::Clients, out: &mut [u8]) -> usize {
        for j in 0..4 {
            let k = (self.cursor + j) % 4;
            let Some(s) = c.get(k) else { continue };
            let Some(dst) = s.destination() else { continue };
            let Some((dev, hop)) = t.lookup(dst, s.source()) else {
                s.discard();
                continue;
            };
            if i != dev {
                continue;
            }
            let port = s.port().unwrap_or(0);
            if !c.owns(k, port) {
                c.get(k).unwrap().discard();
                continue;
            }
            let s = c.get(k).unwrap();
            let pending = self.arp.pending().is_some();
            let n = self.arp.tx(s, t.addr[i].ip, self.mac, hop, dst, out);
            if n > 0 {
                self.cursor = (k + 1) % 4;
                if !pending && self.arp.pending().is_some() {
                    self.owner = k
                } else if i == 0 {
                    let _ = signal(self.pid, 2);
                }
                return n;
            }
        }
        0
    }
}
#[derive(Default)]
struct Stack<'a> {
    tcp: Option<tcp::Pool<'a>>,
    stats: control::Stats,
    job: Option<tools::Job<'a>>,
    n: [Nic; 2],
    c: clients::Clients,
    t: Table,
    dhcp: Option<wireless::Dhcp>,
    client: Pid,
}
impl Stack<'_> {
    fn configure(&mut self, i: usize, a: Address) {
        if self.t.addr[i] != a {
            self.t.addr[i] = a;
            self.n[i].arp = neighbor::Neighbor::default();
            self.c.configure(&self.t)
        }
    }
    fn start(&mut self, i: usize, nic: Pid, app: Pid, dhcp: Pid) -> Result<(), u64> {
        if self.n[i].pid != 0 {
            return Err(2);
        }
        if i == 0 {
            self.configure(
                0,
                Address {
                    ip: ether::IP,
                    bits: 24,
                    gw: ZERO,
                },
            )
        } else {
            self.client = dhcp
        }
        self.c.add(app, self.t.addr[i].ip)?;
        self.c.configure(&self.t);
        self.n[i].pid = nic;
        Ok(())
    }
    fn run(&mut self, mode: u64) -> Result<(), u64> {
        self.n[0].verbose = mode == 1;
        let peer = recv(0, u64::MAX)?;
        let i = usize::from(mode == 4);
        let client = if i == 1 { recv(0, u64::MAX)? } else { 0 };
        let app = recv(0, u64::MAX)?;
        self.start(i, peer, app, client)?;
        if mode == 1 {
            assert_eq!(wait_any([None, None], 0, Interrupt::Virtio, 0), Err(8));
            assert_eq!(
                wait_any([Some(peer), Some(peer)], 0, Interrupt::None, 0),
                Err(3)
            );
            assert_eq!(
                wait_any([None, None], 4, Interrupt::None, now() + 100_000),
                Err(6)
            );
        }
        let mut packet = [0u8; MAX];
        let mut replies = 0;
        loop {
            let peers = core::array::from_fn(|i| (self.n[i].pid != 0).then_some(self.n[i].pid));
            let job = self.job.as_mut().unwrap();
            job.tick(&self.t, &self.n);
            let tcp = self.tcp.as_mut().unwrap();
            tcp.tick(&self.t, &self.n, &mut self.c);
            let until = self
                .n
                .iter()
                .map(|n| n.arp.deadline())
                .min()
                .unwrap()
                .min(job.deadline())
                .min(tcp.deadline());
            let bits = match wait_any(peers, 28, Interrupt::None, until) {
                Err(6) => 0,
                b => b?,
            };
            if bits & CLOSED != 0 {
                return Err(1);
            }
            if bits & SIGNAL != 0 {
                let sig = poll_signal(28)?;
                if sig & 8 != 0 {
                    self.c.register(job.reserved(), tcp, &self.t, job.active())
                }
                if sig & 16 != 0
                    && let Ok(cmd) = recv(0, 0)
                {
                    let value = self.control(cmd);
                    send(0, value)?;
                }
                if sig & 4 != 0 {
                    for n in &self.n {
                        if n.link.is_some() {
                            signal(n.pid, 2)?;
                        }
                    }
                }
            }
            for i in 0..2 {
                let n = &mut self.n[i];
                if n.arp.deadline() <= now() {
                    if n.owner < 4
                        && let Some(s) = self.c.get(n.owner)
                    {
                        s.discard()
                    }
                    n.arp = neighbor::Neighbor::default();
                    if n.link.is_some() {
                        signal(n.pid, 2)?;
                    }
                }
                if bits & (1 << i) == 0 {
                    continue;
                }
                let event = recv(n.pid, 0)?;
                let initial = n.link.is_none();
                if initial {
                    n.attach(event)?
                }
                let (id, len) = if !initial && event == 1 {
                    n.link.as_ref().unwrap().pop(false)?
                } else {
                    (0, 0)
                };
                let link = n.link.as_ref().unwrap();
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        link.slot(false, id).add(HEAD),
                        packet.as_mut_ptr(),
                        len,
                    )
                }
                let out =
                    unsafe { core::slice::from_raw_parts_mut(link.slot(true, id).add(HEAD), MAX) };
                let mut size = 0;
                if i == 1 {
                    if initial {
                        self.dhcp = Some(wireless::Dhcp::new(self.client, n.mac)?)
                    }
                    let d = self.dhcp.as_mut().unwrap();
                    if !initial && event == 2 {
                        d.reset()
                    }
                    if !self.t.static_ip[1] {
                        size = d.step(n.mac, &packet[..len], out);
                        let addr = d.bound.unwrap_or_default();
                        self.configure(1, addr)
                    }
                } else if initial {
                    let iface = ether::Interface {
                        mac: n.mac,
                        gateway: None,
                    };
                    size = iface.request(out);
                }
                let n = &mut self.n[i];
                if size == 0 && len > 0 {
                    size = n.input(
                        i,
                        &self.t,
                        &mut self.c,
                        self.job.as_mut().unwrap(),
                        self.tcp.as_mut().unwrap(),
                        &packet[..len],
                        out,
                    )
                }
                if size == 0 {
                    size = self.job.as_mut().unwrap().output(i, n, out);
                }
                if size == 0 {
                    size = self.tcp.as_mut().unwrap().output(i, n, &self.t, out)
                }
                if size == 0 && (i == 1 || event == 3 && !initial) {
                    size = n.output(i, &self.t, &mut self.c, out)
                }
                if i == 0 && size > 0 && !initial {
                    replies += 1
                }
                let done = mode == 1 && replies == 115;
                n.send(id, size, if done { 2 } else { 1 })?;
                if initial && mode == 3 {
                    send(0, 1)?;
                }
                if done {
                    wait_signal(1, u64::MAX)?;
                    return Ok(());
                }
            }
        }
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(args: *const u64) -> ! {
    let mut banks = core::array::from_fn(|_| bird_transport::Storage::default());
    let pool = tcp::Pool::new(&mut banks);
    let mut storage = bird_transport::Storage::default();
    let tcp = bird_transport::Tcp::new(&mut storage, now());
    exit(
        Stack {
            tcp: Some(pool),
            job: Some(tools::Job::new(tcp)),
            ..Stack::default()
        }
        .run(unsafe { args.read_unaligned() })
        .err()
        .unwrap_or(0),
    )
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(143)
}
mod control;
