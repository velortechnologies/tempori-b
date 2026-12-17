use super::*;
impl Stack<'_> {
    fn rpc(&mut self, cmd: u64) -> Result<u64, u64> {
        let op = cmd >> 56;
        let i = ((cmd >> 48) & 1) as usize;
        let bits = (cmd >> 40) as u8;
        let ip = (cmd as u32).to_be_bytes();
        if (101..=106).contains(&op) {
            return self
                .job
                .as_mut()
                .unwrap()
                .call(cmd, &self.t, &self.c, &self.n);
        }
        if op == 107 {
            if !self.t.static_ip[1]
                && let Some(d) = &self.dhcp
                && d.bound.is_some()
                && d.dns != ZERO
            {
                return Ok(u32::from_be_bytes(d.dns) as u64);
            }
            return Ok(if cfg!(pi_lab) { 0 } else { 0x0a000203 });
        }
        if op == 11 || op == 12 {
            let pid = recv(0, now() + 500_000_000)?;
            if (101..=106).contains(&op) {
                return self
                    .job
                    .as_mut()
                    .unwrap()
                    .call(cmd, &self.t, &self.c, &self.n);
            }
            if op == 107 {
                if !self.t.static_ip[1]
                    && let Some(d) = &self.dhcp
                    && d.bound.is_some()
                    && d.dns != ZERO
                {
                    return Ok(u32::from_be_bytes(d.dns) as u64);
                }
                return Ok(if cfg!(pi_lab) { 0 } else { 0x0a000203 });
            }
            if op == 11 {
                let slot = self.c.remove(pid)?;
                for n in &mut self.n {
                    if n.owner == slot && n.arp.pending().is_some() {
                        n.arp = neighbor::Neighbor::default();
                    }
                }
            } else {
                self.c.add(pid, ZERO)?;
                self.c.configure(&self.t)
            }
            return Ok(0);
        }
        if op == 10 {
            let nic = recv(0, now() + 500_000_000)?;
            let app = recv(0, now() + 500_000_000)?;
            let d = recv(0, now() + 500_000_000)?;
            self.start(i, nic, app, d)?;
            return Ok(0);
        }
        if op == 20 {
            return Ok(self
                .n
                .iter()
                .enumerate()
                .fold(0, |v, (j, n)| v | ((n.pid != 0) as u64) << j));
        }
        let a = self.t.addr[i];
        let n = &self.n[i];
        if n.pid == 0 && op != 3 {
            return Err(3);
        }
        let u = |v: Ip| u32::from_be_bytes(v) as u64;
        match op {
            1 => {
                let a = Address { ip, bits, gw: ZERO };
                if !a.valid() {
                    return Err(3);
                }
                self.t.static_ip[i] = true;
                self.configure(i, a);
            }
            2 => {
                self.t.static_ip[i] = false;
                self.configure(
                    i,
                    if i == 0 {
                        Address {
                            ip: ether::IP,
                            bits: 24,
                            gw: ZERO,
                        }
                    } else {
                        self.dhcp.as_ref().and_then(|d| d.bound).unwrap_or_default()
                    },
                );
                if i == 1
                    && let Some(d) = self.dhcp.as_mut()
                {
                    d.reset();
                    self.configure(i, Address::default())
                }
            }
            3 => {
                let gw = recv(0, now() + 500_000_000)?;
                self.t.add(Route {
                    dst: ip,
                    bits,
                    gw: (gw as u32).to_be_bytes(),
                    dev: i,
                })?;
            }
            4 => {
                let slot = self
                    .t
                    .routes
                    .iter_mut()
                    .find(|r| r.is_some_and(|r| r.dev == i && r.dst == ip && r.bits == bits))
                    .ok_or(3u64)?;
                *slot = None;
            }
            21 => return Ok(u(a.ip) | ((a.bits as u64) << 32)),
            22 => return Ok(u(a.gw)),
            23 => return Ok(n.rx),
            24 => return Ok(n.tx),
            25 => return Ok(n.mac.iter().fold(0, |v, b| (v << 8) | *b as u64)),
            26 | 27 => {
                let r = self
                    .t
                    .routes
                    .get(bits as usize)
                    .copied()
                    .flatten()
                    .filter(|r| r.dev == i);
                return Ok(r.map_or(0, |r| {
                    if op == 26 {
                        1 << 40 | u(r.dst) | ((r.bits as u64) << 32)
                    } else {
                        u(r.gw)
                    }
                }));
            }
            28 | 29 => {
                return Ok(n.arp.entry(bits as usize).map_or(0, |(a, m)| {
                    if op == 28 {
                        u(a)
                    } else {
                        m.iter().fold(0, |v, b| (v << 8) | *b as u64)
                    }
                }));
            }
            _ => return Err(3),
        }
        Ok(0)
    }
    pub(super) fn control(&mut self, cmd: u64) -> u64 {
        self.rpc(cmd).unwrap_or_else(|e| 0u64.wrapping_sub(e))
    }
}
