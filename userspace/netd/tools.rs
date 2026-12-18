//! One foreground transaction, progressed by netd's normal RX, TX and timer events.
use super::*;
use bird_transport::{Tcp, dns};
use ether::ipv4;
const PING: u8 = 103;
const DNS: u8 = 104;
const UDP: u8 = 105;
const TCP: u8 = 106;
const MS: u64 = 1_000_000;
pub struct Job<'a> {
    tcp: Tcp<'a>,
    kind: u8,
    dev: usize,
    local: Ip,
    remote: Ip,
    hop: Ip,
    src: u16,
    port: u16,
    start: u64,
    next: u64,
    until: u64,
    token: u64,
    data: [u8; 300],
    len: usize,
    reply: [u8; 1024],
    used: usize,
    status: u64,
    packet: [u8; 1500],
    pending: usize,
    connected: bool,
    sent: bool,
    closing: bool,
}
impl<'a> Job<'a> {
    pub fn new(tcp: Tcp<'a>) -> Self {
        Self {
            tcp,
            kind: 0,
            dev: 0,
            local: ZERO,
            remote: ZERO,
            hop: ZERO,
            src: 0,
            port: 0,
            start: 0,
            next: 0,
            until: 0,
            token: 0,
            data: [0; 300],
            len: 0,
            reply: [0; 1024],
            used: 0,
            status: 0,
            packet: [0; 1500],
            pending: 0,
            connected: false,
            sent: false,
            closing: false,
        }
    }
    fn finish(&mut self, code: u64) {
        if self.kind == TCP {
            self.tcp.socket().abort();
        }
        self.status = code;
        self.kind = 0;
        self.pending = 0;
    }
    pub fn active(&self) -> u16 {
        if self.kind == TCP { self.src } else { 0 }
    }
    pub fn row(&mut self, out: &mut tempori::net::Text) {
        use core::{fmt::Write, net::Ipv4Addr};
        if self.kind == TCP {
            let _ = write!(
                out,
                "tcp {}:{} {}:{} {} 0\r\n",
                Ipv4Addr::from(self.local),
                self.src,
                Ipv4Addr::from(self.remote),
                self.port,
                self.tcp.socket().state()
            );
        }
    }
    pub fn result(&mut self, data: &[u8]) {
        self.used = data.len();
        self.reply[..self.used].copy_from_slice(data);
        self.status = 1
    }
    pub fn reserved(&self) -> u16 {
        if matches!(self.kind, DNS | UDP) {
            self.src
        } else {
            0
        }
    }
    pub fn deadline(&self) -> u64 {
        if self.kind == 0 {
            u64::MAX
        } else {
            self.next.min(self.until)
        }
    }
    pub fn call(
        &mut self,
        cmd: u64,
        t: &Table,
        c: &clients::Clients,
        links: &[Nic; 2],
        pool: &tcp::Pool,
    ) -> Result<u64, u64> {
        let op = (cmd >> 56) as u8;
        if op == 101 {
            return Ok(if self.status == 1 {
                1 + (self.used as u64) * 256
            } else {
                self.status
            });
        }
        if op == 102 {
            let at = cmd as usize & 0xffff;
            if self.status != 1 || at >= self.used {
                return Err(3);
            }
            let mut b = [0; 8];
            let n = (self.used - at).min(7);
            b[..n].copy_from_slice(&self.reply[at..at + n]);
            return Ok(u64::from_le_bytes(b));
        }
        if self.kind != 0 {
            return Err(2);
        }
        let n = recv(0, now() + 500 * MS)? as usize;
        if n > 256 {
            return Err(3);
        }
        let mut args = [0u8; 256];
        for part in args[..n].chunks_mut(8) {
            part.copy_from_slice(&recv(0, now() + 500 * MS)?.to_le_bytes()[..part.len()]);
        }
        if n < 6 || !matches!(op, PING | DNS | UDP | TCP) {
            return Err(3);
        }
        self.remote = args[..4].try_into().unwrap();
        self.port = u16::from_be_bytes([args[4], args[5]]);
        let (dev, hop) = t.lookup(self.remote, ZERO).ok_or(8u64)?;
        if links[dev].link.is_none() {
            return Err(8);
        }
        self.dev = dev;
        self.hop = hop;
        self.local = t.addr[dev].ip;
        let ts = now();
        self.token = ts.rotate_left(17) ^ ts.wrapping_mul(0x9e3779b97f4a7c15);
        self.src = (0..257u16)
            .map(|k| 49152 + (((self.token >> 24) as u16).wrapping_add(k) & 16383))
            .find(|&p| !pool.used(p) && (0..4).all(|k| !c.owns(k, p)))
            .ok_or(2u64)?;
        self.used = 0;
        self.pending = 0;
        self.sent = false;
        self.connected = false;
        self.closing = false;
        self.start = ts;
        self.until = ts + 5000 * MS;
        self.next = ts;
        match op {
            DNS => {
                self.port = 53;
                self.len =
                    dns::query(self.token as u16, &args[6..n], &mut self.data).ok_or(3u64)?;
            }
            TCP | UDP => {
                if self.port == 0 {
                    return Err(3);
                }
                self.len = n - 6;
                self.data[..self.len].copy_from_slice(&args[6..n]);
                if op == TCP {
                    self.tcp
                        .connect(self.local, self.src, self.remote, self.port)?;
                }
            }
            _ => (),
        }
        self.status = 0;
        self.kind = op;
        Ok(0)
    }
    pub fn tick(&mut self, t: &Table, links: &[Nic; 2]) {
        if self.kind == 0 {
            return;
        }
        let ts = now();
        if t.lookup(self.remote, self.local) != Some((self.dev, self.hop)) {
            self.finish(8);
            return;
        }
        if ts >= self.until {
            self.finish(6);
            return;
        }
        if ts >= self.next {
            self.next = if self.kind == TCP {
                ts + 20 * MS
            } else if self.kind == DNS {
                self.sent = false;
                (ts + 2_000 * MS).min(self.until)
            } else {
                self.until
            };
            if self.kind == TCP && self.pending == 0 {
                self.drive(None);
            }
            if self.kind != TCP || self.pending != 0 {
                let _ = signal(links[self.dev].pid, 2);
            }
        }
    }
    fn drive(&mut self, rx: Option<&[u8]>) {
        if self.pending != 0 {
            return;
        }
        self.pending = self.tcp.poll(now(), rx, &mut self.packet);
        if self.tcp.closed() {
            self.finish(9);
            return;
        }
        let s = self.tcp.socket();
        if !self.connected && s.can_send() {
            self.connected = true;
            if self.len == 0 {
                s.close();
                self.closing = true;
            } else if s.send_slice(&self.data[..self.len]) != Ok(self.len) {
                self.finish(3);
                return;
            }
        }
        if s.can_recv() {
            let n = s.recv_slice(&mut self.reply[self.used..]).unwrap_or(0);
            self.used += n;
            if self.used == self.reply.len() && s.can_recv() {
                self.finish(4);
                return;
            }
            if !self.closing {
                s.close();
                self.closing = true;
            }
        }
        if self.connected && !s.may_recv() && !self.closing {
            s.close();
            self.closing = true;
        }
        if self.pending == 0 {
            self.pending = self.tcp.poll(now(), None, &mut self.packet);
        }
        if self.pending == 0
            && self.closing
            && !self.tcp.socket().may_send()
            && self.tcp.socket().send_queue() == 0
            && (!self.tcp.socket().may_recv() || self.len == 0)
        {
            self.finish(1);
        }
    }
    pub fn input(&mut self, i: usize, mac: [u8; 6], f: &[u8]) -> bool {
        if self.kind == 0
            || i != self.dev
            || f.len() < 42
            || f[..6] != mac
            || f[12..15] != [8, 0, 69]
            || f[26..30] != self.remote
            || f[30..34] != self.local
            || f[22] == 0
            || u16::from_be_bytes([f[20], f[21]]) & !0x4000 != 0
            || ipv4::checksum(&f[14..34]) != 0
        {
            return false;
        }
        let end = 14 + u16::from_be_bytes([f[16], f[17]]) as usize;
        let Some(b) = f.get(34..end) else {
            return false;
        };
        if b.len() < 8 {
            return false;
        }
        match (self.kind, f[23]) {
            (PING, 1)
                if b.len() == 16
                    && b[..2] == [0, 0]
                    && b[4..8] == (self.token as u32).to_be_bytes()
                    && b[8..] == self.token.to_be_bytes()
                    && ipv4::checksum(b) == 0 =>
            {
                self.reply[..8].copy_from_slice(&(now() - self.start).to_le_bytes());
                self.used = 8;
                self.finish(1);
            }
            (DNS | UDP, 17) => {
                let Some(d) = ipv4::udp::parse(self.local, self.remote, b) else {
                    return false;
                };
                if d.dst != self.src || d.src != self.port {
                    return false;
                }
                if self.kind == DNS {
                    if let Some(ip) = dns::answer(&self.data[..self.len], d.payload) {
                        self.reply[..4].copy_from_slice(&ip);
                        self.used = 4;
                        self.finish(1);
                    } else if dns::negative(&self.data[..self.len], d.payload) {
                        self.finish(10)
                    }
                } else if d.payload.len() > self.reply.len() {
                    self.finish(4)
                } else {
                    self.used = d.payload.len();
                    self.reply[..self.used].copy_from_slice(d.payload);
                    self.finish(1);
                }
            }
            (TCP, 6) if b[..2] == self.port.to_be_bytes() && b[2..4] == self.src.to_be_bytes() => {
                self.drive(Some(&f[14..end]))
            }
            _ => return false,
        }
        true
    }
    pub fn output(&mut self, i: usize, n: &mut Nic, out: &mut [u8]) -> usize {
        if self.kind == 0
            || self.dev != i
            || self.kind != TCP && self.sent
            || self.kind == TCP && self.pending == 0
        {
            return 0;
        }
        let Some((_, dst)) = (0..8)
            .filter_map(|k| n.arp.entry(k))
            .find(|x| x.0 == self.hop)
        else {
            if n.arp.pending().is_some() {
                return 0;
            }
            n.owner = 4;
            return n.arp.ask(self.local, n.mac, self.hop, out);
        };
        self.sent = true;
        if self.kind == UDP || self.kind == DNS {
            let k = ipv4::outgoing(
                n.mac,
                dst,
                (self.local, self.src),
                (self.remote, self.port),
                &self.data[..self.len],
                out,
            );
            return k;
        }
        out[..60].fill(0);
        out[..6].copy_from_slice(&dst);
        out[6..12].copy_from_slice(&n.mac);
        out[12..14].copy_from_slice(&[8, 0]);
        if self.kind == TCP {
            let end = 14 + self.pending;
            out[14..end].copy_from_slice(&self.packet[..self.pending]);
            self.pending = 0;
            return end.max(60);
        }
        out[14..24].copy_from_slice(&[69, 0, 0, 36, 0, 0, 64, 0, 64, 1]);
        out[26..30].copy_from_slice(&self.local);
        out[30..34].copy_from_slice(&self.remote);
        out[34] = 8;
        out[38..42].copy_from_slice(&(self.token as u32).to_be_bytes());
        out[42..50].copy_from_slice(&self.token.to_be_bytes());
        for (a, b, c) in [(14, 34, 24), (34, 50, 36)] {
            let v = ipv4::checksum(&out[a..b]);
            out[c..c + 2].copy_from_slice(&v.to_be_bytes());
        }
        60
    }
}
