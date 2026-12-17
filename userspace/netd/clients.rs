use super::*;
use tempori::socket::{Server, UNBIND};
struct Client {
    pid: Pid,
    s: Server,
    ports: [u16; 64],
}
#[derive(Default)]
pub struct Clients {
    a: [Option<Client>; 4],
}
impl Clients {
    pub fn remove(&mut self, pid: Pid) -> Result<usize, u64> {
        let i = self
            .a
            .iter()
            .position(|v| v.as_ref().is_some_and(|c| c.pid == pid))
            .ok_or(3u64)?;
        self.a[i].take().unwrap().s.close()?;
        Ok(i)
    }

    pub fn add(&mut self, pid: Pid, ip: Ip) -> Result<(), u64> {
        if self.a.iter().flatten().any(|c| c.pid == pid) {
            return Err(2);
        }
        let slot = self.a.iter_mut().find(|c| c.is_none()).ok_or(2u64)?;
        *slot = Some(Client {
            pid,
            s: Server::grant(pid, ip)?,
            ports: [0; 64],
        });
        Ok(())
    }
    pub fn get(&mut self, k: usize) -> Option<&mut Server> {
        self.a[k].as_mut().map(|c| &mut c.s)
    }
    pub fn configure(&self, t: &Table) {
        let [a, b] = t.addr;
        for c in self.a.iter().flatten() {
            c.s.configure(if a.ip == ZERO { b.ip } else { a.ip });
            c.s.secondary(b.ip)
        }
    }
    pub fn owns(&self, k: usize, p: u16) -> bool {
        p != 0 && self.a[k].as_ref().is_some_and(|c| c.ports.contains(&p))
    }
    pub fn pair(&self, k: usize) -> Option<(Pid, &Server)> {
        self.a[k].as_ref().map(|c| (c.pid, &c.s))
    }
    pub fn datagram(&self, k: usize) -> Option<(Pid, Ip, u16)> {
        let c = self.a.get(k / 64)?.as_ref()?;
        let p = c.ports[k % 64];
        if p == 0 {
            return None;
        }
        Some((c.pid, c.s.owner(p)?, p))
    }
    pub fn register(&mut self, reserved: u16, tcp: &mut tcp::Pool, t: &Table, active: u16) {
        for i in 0..4 {
            let Some(c) = self.a[i].as_ref() else {
                continue;
            };
            let pid = c.pid;
            let Ok(req) = recv(pid, 0) else { continue };
            if req & tempori::tcp::TAG != 0 {
                tcp.request(pid, c.s.tcp_lane(), req, t, active);
                continue;
            }
            if req & !0xffff == UNBIND {
                let port = req as u16;
                let c = self.a[i].as_mut().unwrap();
                let mut reply = 0;
                if port != 0
                    && let Some(slot) = c.ports.iter_mut().find(|p| **p == port)
                    && c.s.release_port(port)
                {
                    *slot = 0;
                    reply = port;
                }
                c.s.ack(reply);
                continue;
            }
            let used = |p| p == reserved || self.a.iter().flatten().any(|a| a.ports.contains(&p));
            let port = if req == 0 {
                (49152..=49408).find(|p| !used(*p)).unwrap_or(0)
            } else if req <= 65535 && !used(req as u16) {
                req as u16
            } else {
                0
            };
            let c = self.a[i].as_mut().unwrap();
            let res = if !matches!(port, 0 | 67 | 68 | 7007)
                && let Some(slot) = c.ports.iter_mut().find(|p| **p == 0)
            {
                *slot = port;
                port
            } else {
                0
            };
            c.s.ack(res);
        }
    }
    pub fn deliver(&mut self, local: Ip, dst: u16, src: (Ip, u16), data: &[u8]) -> bool {
        for c in self.a.iter_mut().flatten() {
            if c.ports.contains(&dst) && c.s.owner(dst).is_some_and(|a| a == ZERO || a == local) {
                return c.s.deliver(dst, src, data).is_ok();
            }
        }
        false
    }
}
