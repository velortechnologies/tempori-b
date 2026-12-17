// Included in the daemon and the host bus simulator.
use plan::{Mapping, Plan, Station};
const LOGICAL: u32 = 0x10000;
const EMPTY: Station = Station {
    outputs: 0,
    inputs: 0,
    free_fmmus: 0,
    lrw: false,
};
const LEASE_NS: u64 = 50_000_000;
pub struct Chain {
    nodes: [Station; NODES],
    sm: [[u16; 2]; NODES],
    count: usize,
    period: u64,
    dc: bool,
    overlap: bool,
    operational: bool,
    pub active: bool,
    pub next: u64,
    pub expires: u64,
    committed: Option<u64>,
    seq: u64,
    stamp: u64,
    error: u64,
    late: u32,
    position: u8,
    safe: bool,
    outputs: usize,
    inputs: usize,
    measured: [u16; 2],
    expected: [u16; 2],
    diff: u32,
    image: [u8; IMAGE],
    pending: [u8; IMAGE],
}
impl Chain {
    pub const fn new() -> Self {
        Self {
            nodes: [EMPTY; NODES],
            sm: [[0; 2]; NODES],
            count: 0,
            period: 0,
            dc: false,
            overlap: false,
            operational: false,
            active: false,
            next: 0,
            expires: 0,
            committed: None,
            seq: 0,
            stamp: 0,
            error: 0,
            late: 0,
            position: 255,
            safe: false,
            outputs: 0,
            inputs: 0,
            measured: [0; 2],
            expected: [0; 2],
            diff: 0,
            image: [0; IMAGE],
            pending: [0; IMAGE],
        }
    }
    fn status(&self, b: &mut [u8]) {
        b.fill(0);
        for (v, d) in [self.seq, self.stamp, self.error]
            .into_iter()
            .zip(b.chunks_exact_mut(8))
        {
            d.copy_from_slice(&v.to_le_bytes())
        }
        b[24..28].copy_from_slice(&self.late.to_le_bytes());
        for (v, d) in [
            self.outputs as u16,
            self.inputs as u16,
            self.measured[0],
            self.measured[1],
            self.expected[0],
            self.expected[1],
        ]
        .into_iter()
        .zip(b[28..].chunks_exact_mut(2))
        {
            d.copy_from_slice(&v.to_le_bytes())
        }
        b[40] = self.active as u8;
        b[41] = self.safe as u8;
        b[42] = self.position;
        b[43] = self.operational as u8;
        b[44..48].copy_from_slice(&self.diff.to_le_bytes())
    }
}
fn fmmu(m: &Mapping, phys: u16) -> [u8; 16] {
    let mut b = [0; 16];
    b[..4].copy_from_slice(&m.address.to_le_bytes());
    b[4..6].copy_from_slice(&m.bytes.to_le_bytes());
    b[7] = 7;
    b[8..10].copy_from_slice(&phys.to_le_bytes());
    b[11] = if m.input { 1 } else { 2 };
    b[12] = 1;
    b
}
impl Master {
    fn checked_reg(&mut self, p: u8, r: u16, mut data: [u8; 16]) -> R<()> {
        self.write(p, r, &mut data)?;
        let mut actual = [0; 16];
        self.read(p, r, &mut actual)?;
        if data != actual {
            return Err(25);
        }
        Ok(())
    }
    fn reset_fmmus(&mut self, p: u8) -> R<()> {
        if self.word(p, 0x130)? != 1 {
            return Err(13);
        }
        let count = self.word(p, 4)? & 0xff;
        if count > 16 {
            return Err(22);
        }
        for slot in 0..count {
            self.checked_reg(p, 0x600 + slot * 16, [0; 16])?;
        }
        Ok(())
    }
    fn chain_prepare(&mut self, c: &mut Chain, config: &[u8]) -> R<()> {
        let period = u32::from_le_bytes(config[..4].try_into().unwrap());
        let count = config[4] as usize;
        if !(1..=NODES).contains(&count)
            || !(250_000..=10_000_000).contains(&period)
            || config[5] > 1
            || config[6] > 1 || config[7] != 0
        {
            return Err(8);
        }
        c.period = period as u64;
        c.dc = config[5] != 0;
        c.overlap = config[6] != 0;
        if self.wire(7, 0, 0x130, &mut [0; 2])? as usize != count {
            return Err(20);
        }
        // Preflight the entire chain before modifying SM or FMMU.
        for i in 0..count {
            let p = i as u8;
            c.position = p;
            let off = 8 + i * RECORD;
            let e = Expected::decode(config[off..off + RECORD].try_into().unwrap())?;
            if self.word(p, 0x130)? != 2 || e.identity[0] == 0 || e.identity[1] == 0 {
                return Err(13);
            }
            for j in 0..4 {
                if u32::from_le_bytes(self.sii(p, 8 + j as u16 * 2)?) != e.identity[j] {
                    return Err(21);
                }
            }
            let mut caps = [0; 10];
            self.read(p, 0, &mut caps)?;
            let features = u(&caps[8..]);
            if caps[5] < 4 || caps[4] > 16 || u(&self.sii(p, 0x1c)?) & 4 == 0 {
                return Err(22);
            }
            if c.dc {
                if features & 12 != 12 {
                    return Err(26);
                }
                // ESC DL Status 0x0111: each port is a pair (bit 0 closed,
                // bit 1 communicating). Require port 0 upstream, port 1 downstream.
                // Beckhoff ESC section II, table 2: 01 closed, 10 open + link.
                let ports = self.word(p, 0x110)? >> 8;
                let expected = if i + 1 == count { 0x56 } else { 0x5a };
                if ports != expected || self.word(p, 0x980)? & 0xff00 != 0 {
                    return Err(26);
                }
            }
            for j in 0..caps[4] {
                if self.word(p, 0x60c + 16 * j as u16)? & 1 != 0 {
                    return Err(22);
                }
            }
            let node = Station {
                outputs: e.outputs,
                inputs: e.inputs,
                lrw: e.lrw && features & 0x200 == 0,
                free_fmmus: caps[4],
            };
            c.nodes[i] = node;
            c.outputs += e.outputs as usize;
            c.inputs += e.inputs as usize;
        }
        let plan = Plan::with_overlap(LOGICAL, &c.nodes[..count], c.overlap).map_err(|_| 22u64)?;
        if plan.bytes() as usize > IMAGE {
            return Err(22);
        }
        c.count = count;
        for i in 0..count {
            let p = i as u8;
            c.position = p;
            self.prepare_safe(p)?;
            let mut sm = [0; 32];
            self.read(p, 0x800, &mut sm)?;
            let mut ranges = [(0u32, 0u32); 4];
            for j in 0..4 {
                let desc = &sm[j * 8..];
                let start = u(desc) as u32;
                let n = u(&desc[2..]);
                if j >= 2 {
                    let size = if j == 2 {
                        c.nodes[i].outputs
                    } else {
                        c.nodes[i].inputs
                    };
                    if size != n
                        || desc[4] & 15 != if j == 2 { 4 } else { 0 }
                        || (desc[6] & 1 != 0) != (size != 0)
                    {
                        return Err(23);
                    }
                    c.sm[i][j - 2] = start as u16;
                }
                if n == 0 {
                    continue;
                }
                let end = start + (n as u32) * if j < 2 { 1 } else { 3 };
                if start < 4096
                    || end > 65536
                    || ranges[..j].iter().any(|&(a, b)| start < b && end > a)
                {
                    return Err(23);
                }
                ranges[j] = (start, end);
            }
        }
        for m in plan.mappings() {
            let i = m.position as usize;
            c.position = m.position;
            let slot = if m.input && c.nodes[i].outputs != 0 {
                1
            } else {
                0
            };
            self.checked_reg(
                m.position,
                0x600 + slot * 16,
                fmmu(&m, c.sm[i][m.input as usize]),
            )?;
        }
        for (i, s) in plan.segments().enumerate() {
            c.expected[if c.overlap { 0 } else { i }] += s.expected
        }
        if c.dc {
            self.sync_start(c)?
        }
        for i in 0..count {
            let p = i as u8;
            c.position = p;
            self.write(p, 0x120, &mut [4, 0])?;
            loop {
                let s = self.word(p, 0x130)?;
                if s == 4 {
                    break;
                }
                if s & 16 != 0 {
                    return Err(0x10000 | self.word(p, 0x134)? as u64);
                }
                if s != 2 {
                    return Err(13);
                }
                sleep_until(now() + 100_000)
            }
            // Some ESC firmware rewrites the layout during the transition.
            let mut sm = [0; 16];
            self.read(p, 0x810, &mut sm)?;
            for (j, size) in [c.nodes[i].outputs, c.nodes[i].inputs]
                .into_iter()
                .enumerate()
            {
                let b = &sm[j * 8..];
                if u(b) != c.sm[i][j]
                    || u(&b[2..]) != size
                    || (b[6] & 1 != 0) != (size != 0)
                    || b[4] & 15 != if j == 0 { 4 } else { 0 }
                {
                    return Err(23);
                }
            }
        }
        let plan = Plan::with_overlap(LOGICAL, &c.nodes[..count], c.overlap).map_err(|_| 22u64)?;
        for m in plan.mappings() {
            let i = m.position as usize;
            c.position = m.position;
            let slot = u16::from(m.input && c.nodes[i].outputs != 0);
            let mut actual = [0; 16];
            self.read(m.position, 0x600 + slot * 16, &mut actual)?;
            if actual != fmmu(&m, c.sm[i][m.input as usize]) {
                return Err(25);
            }
        }
        c.position = 255;
        c.next = now();
        c.expires = c.next + LEASE_NS;
        self.chain_tick(c)?;
        // Only a test transport has a qualified output profile at present.
        if self.qualified(config) {
            self.enable_qualified(c)?;
        }
        c.active = true;
        Ok(())
    }
}
impl Master {
    fn qualified(&self, config: &[u8]) -> bool {
        #[cfg(test)]
        {
            approved_simulation(config)
        }
        #[cfg(not(test))]
        {
            let _ = config;
            false
        }
    }
    fn enable_qualified(&mut self, c: &mut Chain) -> R<()> {
        if c.seq != 1 || c.measured != c.expected || c.pending.iter().any(|&v| v != 0) {
            return Err(28);
        }
        self.checked_op(c)
    }
    fn check_watchdogs(&mut self, c: &mut Chain) -> R<()> {
        self.end = c.next.min(c.expires);
        for i in 0..c.count {
            let p = i as u8;
            c.position = p;
            if c.nodes[i].outputs != 0 {
                let div = self.word(p, 0x400)? as u64;
                let time = self.word(p, 0x420)? as u64;
                let watchdog = (div + 2) * 40 * time;
                if watchdog < c.period * 2
                    || watchdog > LEASE_NS
                    || self.word(p, 0x814)? & 0x40 == 0
                    || self.word(p, 0x440)? & 1 == 0
                {
                    return Err(28);
                }
            }
        }
        c.position = 255;
        Ok(())
    }
    fn checked_op(&mut self, c: &mut Chain) -> R<()> {
        self.check_watchdogs(c)?;
        for i in 0..c.count {
            c.position = i as u8;
            self.write(i as u8, 0x120, &mut [8, 0])?
        }
        for i in 0..c.count {
            c.position = i as u8;
            loop {
                match self.word(i as u8, 0x130)? {
                    8 => break,
                    4 => sleep_until(now() + 10_000),
                    _ => return Err(19),
                }
            }
        }
        c.position = 255;
        c.operational = true;
        Ok(())
    }
    fn chain_tick(&mut self, c: &mut Chain) -> R<()> {
        let t = now();
        if t >= c.expires {
            return Err(17);
        }
        c.late = c
            .late
            .max(t.saturating_sub(c.next).min(u32::MAX as u64) as u32);
        self.end = (c.next + c.period).min(c.expires);
        if t >= self.end {
            return Err(27);
        }
        if c.committed.is_some_and(|seq| seq != c.seq) {
            return Err(30);
        }
        c.measured = [0; 2];
        if self.wire(7, 0, 0x130, &mut [0; 2])? as usize != c.count {
            return Err(20);
        }
        for i in 0..c.count {
            c.position = i as u8;
            if self.word(i as u8, 0x130)? != if c.operational { 8 } else { 4 } {
                return Err(19);
            }
            if c.operational && c.nodes[i].outputs != 0 && self.word(i as u8, 0x440)? & 1 == 0 {
                return Err(28);
            }
        }
        c.position = 255;
        if c.dc {
            self.sync_check(c)?
        }
        let plan = Plan::with_overlap(LOGICAL, &c.nodes[..c.count], c.overlap).map_err(|_| 22u64)?;
        // The previous snapshot is inaccessible during tick; only commit on full success.
        c.image.fill(0);
        c.image[..c.outputs].copy_from_slice(&c.pending[..c.outputs]);
        for (i, s) in plan.segments().enumerate() {
            let off = (s.address - LOGICAL) as usize;
            let data = &mut c.image[off..off + s.bytes as usize];
            if c.overlap {
                c.position = i as u8;
            }
            let actual = self.datagram(s.command as u8, s.address, data)?;
            let counter = &mut c.measured[if c.overlap { 0 } else { i }];
            *counter = counter.saturating_add(actual);
            if actual != s.expected {
                return Err(5);
            }
            if c.overlap {
                c.image.copy_within(off..off + s.bytes as usize, c.outputs + off);
                c.position = 255;
            }
        }
        c.image[..c.outputs].copy_from_slice(&c.pending[..c.outputs]);
        let done = now();
        if done >= self.end {
            return Err(27);
        }
        c.seq += 1;
        c.stamp = done;
        c.next += c.period;
        Ok(())
    }
    fn chain_shutdown(&mut self, c: &mut Chain, reason: u64) -> R<()> {
        c.active = false;
        c.operational = false;
        c.error = reason;
        c.image.fill(0);
        c.pending.fill(0);
        c.safe = false;
        if c.count == 0 {
            return Ok(());
        }
        // Do not assume the chain still has the same physical station positions.
        // Broadcast INIT (never OP) even if an intermediate station disappeared.
        self.end = now() + 100_000_000;
        let n = c.count;
        c.count = 0;
        let mut ok = self.wire(8, 0, 0x120, &mut [1, 0]).ok() == Some(n as u16);
        for i in 0..n {
            let p = i as u8;
            loop {
                match self.word(p, 0x130) {
                    Ok(1) => break,
                    Ok(_) if now() < self.end => sleep_until(now() + 100_000),
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
        }
        c.safe = ok;
        if ok {
            for i in 0..n {
                let p = i as u8;
                if c.dc {
                    self.write(p, 0x981, &mut [0])?
                }
                let node = c.nodes[i];
                let used = (node.outputs != 0) as u16 + (node.inputs != 0) as u16;
                for j in 0..used {
                    self.checked_reg(p, 0x600 + 16 * j, [0; 16])?
                }
            }
            Ok(())
        } else {
            Err(29)
        }
    }
    fn chain_call(&mut self, c: &mut Chain, op: u8, b: &mut [u8]) -> R<()> {
        match op {
            CHAIN_START if !c.active => {
                *c = Chain::new();
                if let Err(e) = self.chain_prepare(c, b) {
                    let stop = self.chain_shutdown(c, e);
                    stop?;
                    return Err(e);
                }
            }
            CHAIN_GET if c.active => {
                if now() >= c.expires || now() >= c.next + c.period {
                    return Err(17);
                }
                c.status(&mut b[..HEADER]);
                b[HEADER..].copy_from_slice(&c.image);
                if c.outputs == 0 {
                    c.expires = now() + LEASE_NS
                }
            }
            CHAIN_DIAG => c.status(b),
            CHAIN_PUT_FOR if c.active && c.outputs > 0 && b.len() == 16 + c.outputs => {
                let t = now();
                if t >= c.expires
                    || t >= c.next
                    || c.committed == Some(c.seq)
                    || b[..8] != c.seq.to_le_bytes()
                    || b[8..16] != c.stamp.to_le_bytes()
                {
                    return Err(30);
                }
                if !c.operational && b[16..].iter().any(|&v| v != 0) {
                    return Err(8);
                }
                c.pending[..c.outputs].copy_from_slice(&b[16..]);
                c.committed = Some(c.seq);
                c.expires = t + LEASE_NS;
            }
            CHAIN_PUT if c.active && c.outputs == b.len() => {
                if c.committed.is_some() {
                    return Err(30);
                }
                let t = now();
                if t >= c.expires {
                    return Err(17);
                }
                if !c.operational && b.iter().any(|&v| v != 0) {
                    return Err(8);
                }
                c.pending[..b.len()].copy_from_slice(b);
                c.expires = t + LEASE_NS;
            }
            CHAIN_STOP if c.active => self.chain_shutdown(c, 0)?,
            _ => return Err(17),
        }
        Ok(())
    }
}
