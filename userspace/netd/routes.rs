pub type Ip = [u8; 4];
pub const ZERO: Ip = [0; 4];
pub fn mask(bits: u8) -> u32 {
    u32::MAX.checked_shl(32 - bits as u32).unwrap_or(0)
}
pub fn network(ip: Ip, bits: u8) -> Ip {
    (u32::from_be_bytes(ip) & mask(bits)).to_be_bytes()
}
pub fn unicast(ip: Ip) -> bool {
    matches!(ip[0],1..=126|128..=223)
}
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Address {
    pub ip: Ip,
    pub bits: u8,
    pub gw: Ip,
}
impl Address {
    pub fn valid(self) -> bool {
        (1..=30).contains(&self.bits)
            && self.host(self.ip)
            && (self.gw == ZERO || self.gw != self.ip && self.host(self.gw))
    }
    pub fn host(self, ip: Ip) -> bool {
        let m = mask(self.bits);
        let v = u32::from_be_bytes(ip);
        unicast(ip) && v & m == u32::from_be_bytes(self.ip) & m && v & !m != 0 && v & !m != !m
    }
}
#[derive(Clone, Copy, Default)]
pub struct Route {
    pub dst: Ip,
    pub bits: u8,
    pub gw: Ip,
    pub dev: usize,
}
#[derive(Default)]
pub struct Table {
    pub addr: [Address; 2],
    pub static_ip: [bool; 2],
    pub routes: [Option<Route>; 8],
}
impl Table {
    pub fn add(&mut self, r: Route) -> Result<(), u64> {
        if r.dev >= 2
            || r.bits > 32
            || network(r.dst, r.bits) != r.dst
            || !self.addr[r.dev].host(r.gw)
            || r.gw == self.addr[r.dev].ip
        {
            return Err(3);
        }
        if self
            .routes
            .iter()
            .flatten()
            .any(|e| e.dst == r.dst && e.bits == r.bits)
        {
            return Err(2);
        }
        *self.routes.iter_mut().find(|e| e.is_none()).ok_or(2u64)? = Some(r);
        Ok(())
    }
    pub fn lookup(&self, ip: Ip, bind: Ip) -> Option<(usize, Ip)> {
        if !unicast(ip) || self.addr.iter().any(|a| ip == a.ip) {
            return None;
        }
        let mut best = None;
        let mut score = 0;
        for (i, &a) in self.addr.iter().enumerate() {
            if a.ip == ZERO || bind != ZERO && bind != a.ip {
                continue;
            }
            if network(ip, a.bits) == network(a.ip, a.bits) {
                if !a.host(ip) {
                    return None;
                }
                if a.bits * 2 + 2 > score {
                    score = a.bits * 2 + 2;
                    best = Some((i, ip))
                }
            } else if a.gw != ZERO && score == 0 {
                score = 1;
                best = Some((i, a.gw))
            }
        }
        for r in self.routes.iter().flatten() {
            let a = self.addr[r.dev];
            if a.ip != ZERO
                && (bind == ZERO || bind == a.ip)
                && a.host(r.gw)
                && a.ip != r.gw
                && network(ip, r.bits) == r.dst
                && r.bits * 2 + 2 > score
            {
                score = r.bits * 2 + 2;
                best = Some((r.dev, r.gw))
            }
        }
        best
    }
}
#[test]
fn longest() {
    let mut t = Table::default();
    let gw = [10, 1, 1, 1];
    let dst = [172, 16, 2, 5];
    t.addr[1] = Address {
        ip: [10, 1, 0, 9],
        bits: 23,
        gw,
    };
    t.addr[0] = Address {
        ip: [192, 168, 0, 1],
        bits: 25,
        gw: ZERO,
    };
    assert!(t.addr[1].valid());
    assert_eq!(t.lookup(dst, ZERO), Some((1, gw)));
    assert_eq!(t.lookup([192, 168, 0, 127], ZERO), None);
    let via = [192, 168, 0, 2];
    t.add(Route {
        dst: [172, 16, 0, 0],
        bits: 16,
        gw: via,
        dev: 0,
    })
    .unwrap();
    assert_eq!(t.lookup(dst, ZERO), Some((0, via)));
    assert_eq!(t.lookup(dst, t.addr[1].ip), Some((1, gw)));
    t.addr[1] = Address::default();
    assert_eq!(t.lookup([8; 4], ZERO), None);
    assert_eq!(t.lookup(dst, ZERO), Some((0, via)));
}
