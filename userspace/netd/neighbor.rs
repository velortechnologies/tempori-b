// One pending socket slot, retained during address resolution.
use super::{
    ether::{Ip, Mac},
    *,
};
use tempori::socket::Server;
#[derive(Default)]
pub struct Neighbor {
    cache: [Option<(Ip, Mac, u64)>; 8],
    query: Option<(Ip, u64)>,
    next: usize,
}
impl Neighbor {
    pub fn pending(&self) -> Option<Ip> {
        self.query.map(|v| v.0)
    }
    pub fn deadline(&self) -> u64 {
        self.query.map_or(u64::MAX, |q| q.1)
    }
    pub fn entry(&self, i: usize) -> Option<(Ip, Mac)> {
        self.cache
            .get(i)
            .copied()
            .flatten()
            .filter(|v| now() < v.2)
            .map(|v| (v.0, v.1))
    }
    pub fn learn(&mut self, ip: Ip, mac: Mac) {
        let i = self
            .cache
            .iter()
            .position(|v| v.is_some_and(|a| a.0 == ip))
            .unwrap_or_else(|| {
                let k = self.next;
                self.next = (k + 1) % 8;
                k
            });
        self.cache[i] = Some((ip, mac, now() + 30_000_000_000));
        if self.pending() == Some(ip) {
            self.query = None
        }
    }
    pub fn reply(&mut self, local: Ip, mac: Mac, f: &[u8]) -> bool {
        let Some((ip, end)) = self.query else {
            return false;
        };
        if f.len() < 42
            || now() >= end
            || f[..6] != mac
            || f[6] & 1 != 0
            || f[6..12] == [0; 6]
            || f[6..12] == mac
            || f[12..22] != [8, 6, 0, 1, 8, 0, 6, 4, 0, 2]
            || f[22..28] != f[6..12]
            || f[28..32] != ip
            || f[32..38] != mac
            || f[38..42] != local
        {
            return false;
        }
        self.learn(ip, f[6..12].try_into().unwrap());
        true
    }
    pub fn tx(
        &mut self,
        s: &mut Server,
        local: Ip,
        mac: Mac,
        ip: Ip,
        dest: Ip,
        out: &mut [u8],
    ) -> usize {
        if let Some((_, dst)) = (0..8).filter_map(|i| self.entry(i)).find(|v| v.0 == ip) {
            let mut data = [0; tempori::socket::MAX];
            if let Some(src) = s.port()
                && let Ok((n, to)) = s.outgoing(&mut data)
                && to.0 == dest
            {
                return ether::ipv4::outgoing(mac, dst, (local, src), to, &data[..n], out);
            }
            return 0;
        }
        self.ask(local, mac, ip, out)
    }
    pub fn ask(&mut self, local: Ip, mac: Mac, ip: Ip, out: &mut [u8]) -> usize {
        if self.query.is_some() {
            return 0;
        }
        self.query = Some((ip, now() + 1_000_000_000));
        out[..60].fill(0);
        out[..6].fill(255);
        out[6..12].copy_from_slice(&mac);
        out[12..22].copy_from_slice(&[8, 6, 0, 1, 8, 0, 6, 4, 0, 1]);
        out[22..28].copy_from_slice(&mac);
        out[28..32].copy_from_slice(&local);
        out[38..42].copy_from_slice(&ip);
        60
    }
}
