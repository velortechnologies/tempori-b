//! A bounded set of independent IP endpoints. A listener owns a single
//! handshake slot; accept moves that stream out and rearms the listener.
use super::*;
use bird_transport::{Storage, Tcp, TcpState as State};
use core::{fmt::Write, net::Ipv4Addr};
use tempori::{bpoll::*, socket::Endpoint, tcp::*};
const MS: u64 = 1_000_000;
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Free,
    Bound,
    Listener,
    Stream,
    Draining,
    Failed,
}
struct Conn<'a> {
    tcp: Tcp<'a>,
    mode: Mode,
    id: u64,
    owner: Pid,
    local: Endpoint,
    peer: Endpoint,
    dev: usize,
    packet: [u8; 1500],
    pending: usize,
    deadline: u64,
    fin: bool,
    established: bool,
}
impl Conn<'_> {
    fn free(&mut self) {
        self.tcp.socket().abort();
        self.mode = Mode::Free;
        self.pending = 0;
        self.id = 0
    }
    fn listen(&mut self) -> Result<(), u64> {
        self.tcp.listen(self.local.0, self.local.1)?;
        self.tcp.socket().set_timeout(None);
        self.mode = Mode::Listener;
        self.peer = (ZERO, 0);
        self.pending = 0;
        self.deadline = u64::MAX;
        self.fin = false;
        self.established = false;
        Ok(())
    }
    fn flags(&mut self) -> u64 {
        let s = self.tcp.socket();
        let m = match self.mode {
            Mode::Listener if matches!(s.state(), State::Established | State::CloseWait) => {
                READABLE
            }
            Mode::Failed => ERROR | HANGUP,
            Mode::Stream => {
                let mut m = 0;
                if s.can_recv() {
                    m |= READABLE
                }
                if s.can_send() && !self.fin {
                    m |= WRITABLE
                }
                if self.established && !s.may_recv() {
                    m |= HANGUP | READABLE
                }
                if s.state() == State::Closed && !self.fin {
                    m |= ERROR | HANGUP
                }
                m
            }
            _ => 0,
        };
        m as u64
    }
    fn drive(&mut self, ts: u64, rx: Option<&[u8]>) {
        // Unresolved ARP or a full link queue must not suspend deadlines.
        if self.pending != 0 && ts >= self.deadline {
            self.pending = 0;
            match self.mode {
                Mode::Draining => self.free(),
                Mode::Listener => {
                    let _ = self.listen();
                }
                Mode::Stream => self.mode = Mode::Failed,
                _ => {}
            }
            return;
        }
        if self.pending != 0 || !matches!(self.mode, Mode::Listener | Mode::Stream | Mode::Draining)
        {
            return;
        }
        self.pending = self.tcp.poll(ts, rx, &mut self.packet);
        let state = self.tcp.socket().state();
        if matches!(state, State::Established | State::CloseWait) {
            self.established = true;
            if self.mode == Mode::Stream {
                self.tcp.socket().set_timeout(None);
                self.deadline = u64::MAX;
            }
        }
        if self.mode == Mode::Listener {
            if state == State::Listen {
                self.peer = (ZERO, 0)
            }
            if state == State::Closed || ts >= self.deadline {
                let _ = self.listen();
            }
        } else if self.mode == Mode::Draining {
            if (matches!(state, State::Closed | State::TimeWait) && self.pending == 0)
                || ts >= self.deadline
            {
                self.free()
            }
        } else if state == State::Closed && !self.fin || ts >= self.deadline {
            self.mode = Mode::Failed
        }
    }
    fn close(&mut self) {
        if self.mode == Mode::Stream && self.established {
            self.tcp.socket().close();
            self.mode = Mode::Draining;
            self.deadline = now() + 5000 * MS;
        } else {
            self.free()
        }
    }
}
pub struct Pool<'a> {
    slots: [Conn<'a>; SLOTS],
    generation: u64,
    cursor: usize,
    next: u64,
    pub console: Option<u64>,
    until: u64,
    reply: [u8; 1024],
    used: usize,
    text: [u8; 250],
    len: usize,
}
impl<'a> Pool<'a> {
    pub fn new(storage: &'a mut [Storage<'a>; SLOTS]) -> Self {
        let mut it = storage.iter_mut();
        Self {
            slots: core::array::from_fn(|i| Conn {
                tcp: Tcp::new(it.next().unwrap(), now() ^ i as u64),
                mode: Mode::Free,
                id: 0,
                owner: 0,
                local: (ZERO, 0),
                peer: (ZERO, 0),
                dev: 0,
                packet: [0; 1500],
                pending: 0,
                deadline: u64::MAX,
                fin: false,
                established: false,
            }),
            generation: 0,
            cursor: 0,
            next: u64::MAX,
            console: None,
            until: 0,
            reply: [0; 1024],
            used: 0,
            text: [0; 250],
            len: 0,
        }
    }
    fn allocate(&mut self, pid: Pid, local: Endpoint, dev: usize) -> Result<usize, u64> {
        let k = self
            .slots
            .iter()
            .position(|s| s.mode == Mode::Free)
            .ok_or(2u64)?;
        if self.generation >= (1 << 51) - 1 {
            return Err(2);
        }
        self.generation += 1;
        let s = &mut self.slots[k];
        s.id = (self.generation << 3) | k as u64;
        s.owner = pid;
        s.local = local;
        s.peer = (ZERO, 0);
        s.dev = dev;
        s.mode = Mode::Bound;
        s.pending = 0;
        s.fin = false;
        s.established = false;
        s.deadline = u64::MAX;
        self.next = 0;
        Ok(k)
    }
    pub fn used(&self, port: u16) -> bool {
        self.slots
            .iter()
            .any(|s| s.mode != Mode::Free && s.local.1 == port)
    }
    fn bind(
        &mut self,
        pid: Pid,
        mut local: Endpoint,
        t: &Table,
        reserved: u16,
    ) -> Result<u64, u64> {
        let dev = t
            .addr
            .iter()
            .position(|a| a.ip != ZERO && (local.0 == ZERO || local.0 == a.ip))
            .ok_or(8u64)?;
        local.0 = t.addr[dev].ip;
        if local.1 == 0 {
            let seed = now() as u16;
            local.1 = (0..16)
                .map(|i| 49152 + (seed.wrapping_add(i) & 16383))
                .find(|&p| p != reserved && !self.used(p))
                .ok_or(2u64)?
        }
        if local.1 == reserved || self.used(local.1) {
            return Err(2);
        }
        let k = self.allocate(pid, local, dev)?;
        Ok(self.slots[k].id)
    }
    fn key(&self, pid: Pid, id: u64) -> Result<usize, u64> {
        let k = id as usize & 7;
        let s = &self.slots[k];
        if id == 0 || s.id != id || s.owner != pid || s.mode == Mode::Draining {
            return Err(8);
        }
        Ok(k)
    }
    fn accept(&mut self, k: usize) -> Result<u64, u64> {
        let s = &mut self.slots[k];
        if s.mode != Mode::Listener {
            return Err(3);
        }
        if s.flags() == 0 {
            return Err(2);
        }
        let (pid, local, dev, listener) = (s.owner, s.local, s.dev, s.id);
        let j = self.allocate(pid, local, dev)?;
        let new_id = self.slots[j].id;
        if let Err(e) = self.slots[j].listen() {
            self.slots[j].free();
            return Err(e);
        }
        self.slots.swap(j, k);
        self.slots[k].id = listener;
        let child = &mut self.slots[j];
        child.id = new_id;
        child.mode = Mode::Stream;
        child.deadline = u64::MAX;
        Ok(new_id)
    }
    fn rpc(&mut self, pid: Pid, l: Lane, req: u64, t: &Table, reserved: u16) -> Result<u64, u64> {
        let op = req as u8;
        let id = (req & !TAG) >> 8;
        let arg = l.arg();
        let addr = (((arg >> 16) as u32).to_be_bytes(), arg as u16);
        if op == BIND {
            return self.bind(pid, addr, t, reserved);
        }
        let k = self.key(pid, id)?;
        let s = &mut self.slots[k];
        let mut data = [0; CHUNK];
        match op {
            CLOSE => {
                s.close();
                Ok(0)
            }
            LOCAL => Ok(pack(s.local)),
            PEER if s.established => Ok(pack(s.peer)),
            LISTEN if s.mode == Mode::Bound => {
                s.listen()?;
                Ok(0)
            }
            ACCEPT => self.accept(k),
            CONNECT if s.mode == Mode::Bound => {
                if addr.1 == 0 || t.lookup(addr.0, s.local.0).is_none() {
                    return Err(8);
                }
                s.tcp.connect(s.local.0, s.local.1, addr.0, addr.1)?;
                s.mode = Mode::Stream;
                s.deadline = now() + 5000 * MS;
                s.peer = addr;
                Ok(0)
            }
            _ if s.mode == Mode::Failed => Err(9),
            _ if s.mode != Mode::Stream => Err(3),
            _ if !s.established => Err(2),
            FIN => {
                s.tcp.socket().close();
                s.fin = true;
                Ok(0)
            }
            SEND if (1..=CHUNK as u64).contains(&arg) => {
                if s.fin {
                    return Err(7);
                }
                let b = &mut data[..arg as usize];
                l.copy_in(b);
                match s.tcp.socket().send_slice(b) {
                    Ok(0) => Err(2),
                    Ok(n) => Ok(n as u64),
                    Err(_) => Err(7),
                }
            }
            RECV if (1..=CHUNK as u64).contains(&arg) => {
                let sock = s.tcp.socket();
                if !sock.can_recv() {
                    return if sock.may_recv() { Err(2) } else { Ok(0) };
                }
                let n = sock
                    .recv_slice(&mut data[..arg as usize])
                    .map_err(|_| 9u64)?;
                l.copy_out(&data[..n]);
                Ok(n as u64)
            }
            _ => Err(3),
        }
    }
    fn publish(&mut self, pid: Pid, l: Lane) {
        for (k, s) in self.slots.iter_mut().enumerate() {
            let state = if s.owner == pid && !matches!(s.mode, Mode::Free | Mode::Draining) {
                s.id << 4 | s.flags()
            } else {
                0
            };
            l.publish(k, state, pid)
        }
    }
    pub fn request(&mut self, pid: Pid, l: Lane, req: u64, t: &Table, reserved: u16) {
        let r = self.rpc(pid, l, req, t, reserved);
        self.next = 0;
        self.publish(pid, l);
        l.reply(pid, r)
    }
    pub fn remove(&mut self, pid: Pid) {
        for s in &mut self.slots {
            if s.owner == pid {
                s.free()
            }
        }
    }
    pub fn deadline(&self) -> u64 {
        self.next
    }
    pub fn tick(&mut self, t: &Table, links: &[Nic; 2], c: &mut clients::Clients) {
        let ts = now();
        self.next = u64::MAX;
        let mut active = false;
        for s in &mut self.slots {
            if s.mode == Mode::Free {
                continue;
            }
            active = true;
            if t.addr[s.dev].ip != s.local.0
                || s.peer.1 != 0 && t.lookup(s.peer.0, s.local.0).is_none()
            {
                if s.mode == Mode::Draining {
                    s.free()
                } else {
                    s.mode = Mode::Failed;
                    s.pending = 0
                }
            }
            s.drive(ts, None);
            if s.pending != 0 && links[s.dev].arp.pending().is_none() {
                let _ = signal(links[s.dev].pid, 2);
            }
        }
        if active {
            self.next = ts + 10 * MS;
            for j in 0..4 {
                if let Some((pid, s)) = c.pair(j) {
                    if !s.alive() {
                        self.remove(pid);
                        continue;
                    }
                    self.publish(pid, s.tcp_lane())
                }
            }
        }
    }
    pub fn input(&mut self, i: usize, mac: [u8; 6], f: &[u8], t: &Table) -> bool {
        if f.len() < 54
            || f[..6] != mac
            || f[12..15] != [8, 0, 69]
            || f[23] != 6
            || f[22] == 0
            || f[30..34] != t.addr[i].ip
            || u16::from_be_bytes([f[20], f[21]]) & !0x4000 != 0
            || ether::ipv4::checksum(&f[14..34]) != 0
        {
            return false;
        }
        let end = 14 + u16::from_be_bytes([f[16], f[17]]) as usize;
        if !(54..=f.len()).contains(&end) {
            return false;
        }
        let src = (
            f[26..30].try_into().unwrap(),
            u16::from_be_bytes([f[34], f[35]]),
        );
        let port = u16::from_be_bytes([f[36], f[37]]);
        if src.1 == 0 || t.lookup(src.0, t.addr[i].ip).is_none() {
            return false;
        }
        let exact = self.slots.iter().position(|s| {
            s.dev == i
                && s.local == (t.addr[i].ip, port)
                && s.peer == src
                && matches!(s.mode, Mode::Stream | Mode::Listener | Mode::Draining)
        });
        let Some(k) = exact.or_else(|| {
            self.slots.iter().position(|s| {
                s.dev == i
                    && s.local == (t.addr[i].ip, port)
                    && s.mode == Mode::Listener
                    && s.peer.1 == 0
                    && f[47] & 0x17 == 2
            })
        }) else {
            return false;
        };
        let s = &mut self.slots[k];
        let ts = now();
        s.drive(ts, Some(&f[14..end]));
        if s.mode == Mode::Listener && s.peer.1 == 0 && s.tcp.socket().state() == State::SynReceived
        {
            s.peer = src;
            s.deadline = ts + 5000 * MS
        }
        true
    }
    pub fn output(&mut self, i: usize, n: &mut Nic, t: &Table, out: &mut [u8]) -> usize {
        for step in 0..SLOTS {
            let k = (self.cursor + step) % SLOTS;
            let s = &mut self.slots[k];
            if s.dev != i || s.pending == 0 {
                continue;
            }
            let Some((_, hop)) = t.lookup(s.peer.0, s.local.0) else {
                continue;
            };
            let Some((_, dst)) = (0..8).filter_map(|j| n.arp.entry(j)).find(|x| x.0 == hop) else {
                if n.arp.pending().is_some() {
                    continue;
                }
                n.owner = 4;
                return n.arp.ask(s.local.0, n.mac, hop, out);
            };
            out[..60].fill(0);
            out[..6].copy_from_slice(&dst);
            out[6..12].copy_from_slice(&n.mac);
            out[12..14].copy_from_slice(&[8, 0]);
            let end = 14 + s.pending;
            out[14..end].copy_from_slice(&s.packet[..s.pending]);
            s.pending = 0;
            self.cursor = (k + 1) % SLOTS;
            return end.max(60);
        }
        0
    }
}
impl Pool<'_> {
    pub fn console_start(&mut self, t: &Table, reserved: u16) -> Result<u64, u64> {
        let end = now() + 500 * MS;
        let n = recv(0, end)? as usize;
        if !(6..=256).contains(&n) {
            return Err(3);
        }
        let mut buf = [0; 256];
        for part in buf[..n].chunks_mut(8) {
            part.copy_from_slice(&recv(0, end)?.to_le_bytes()[..part.len()])
        }
        let port = u16::from_be_bytes([buf[4], buf[5]]);
        if port == 0 {
            return Err(3);
        }
        if let Some(id) = self.console.take() {
            if let Ok(k) = self.key(0, id) {
                self.slots[k].close()
            }
        }
        let id = self.bind(0, (buf[..4].try_into().unwrap(), port), t, reserved)?;
        let s = &mut self.slots[id as usize & 7];
        s.listen()?;
        self.console = Some(id);
        self.until = now() + 30_000 * MS;
        self.len = n - 6;
        self.text[..self.len].copy_from_slice(&buf[6..n]);
        self.used = 0;
        Ok(0)
    }
    pub fn status(&mut self, id: u64) -> Result<u64, u64> {
        let k = self.key(0, id)?;
        let s = &mut self.slots[k];
        if now() >= self.until || s.mode == Mode::Failed {
            let code = if s.mode == Mode::Failed { 9 } else { 6 };
            s.close();
            self.console = None;
            return Ok(code);
        }
        if s.mode == Mode::Listener && s.established {
            s.mode = Mode::Stream;
            s.deadline = u64::MAX
        }
        if s.mode != Mode::Stream {
            return Ok(0);
        }
        if s.tcp.socket().can_recv() {
            self.used = s
                .tcp
                .socket()
                .recv_slice(&mut self.reply)
                .map_err(|_| 9u64)?;
        } else if s.tcp.socket().may_recv() {
            return Ok(0);
        }
        if self.len != 0 && s.tcp.socket().send_slice(&self.text[..self.len]) != Ok(self.len) {
            s.free();
            self.console = None;
            return Ok(9);
        }
        s.close();
        self.next = 0;
        self.console = None;
        Ok(1 + 256 * self.used as u64)
    }
    pub fn result(&self) -> &[u8] {
        &self.reply[..self.used]
    }
    pub fn row(&mut self, idx: usize, out: &mut tempori::net::Text) {
        let s = &mut self.slots[idx];
        if s.mode == Mode::Free {
            return;
        }
        let state = match s.mode {
            Mode::Bound => "BOUND",
            Mode::Failed => "ERROR",
            _ => "",
        };
        let _ = write!(
            out,
            "tcp {}:{} {}:{} ",
            Ipv4Addr::from(s.local.0),
            s.local.1,
            Ipv4Addr::from(s.peer.0),
            s.peer.1
        );
        if state.is_empty() {
            let _ = write!(out, "{}", s.tcp.socket().state());
        } else {
            let _ = out.write_str(state);
        }
        let _ = write!(out, " {}\r\n", s.owner);
    }
}
