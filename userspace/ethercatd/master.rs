use super::*;
type R<T> = Result<T, u64>;
pub struct Master {
    pub idx: u8,
    pub ctr: [[u8; 2]; 255],
    pub end: u64,
}
fn u(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}
impl Master {
    fn wire(&mut self, cmd: u8, pos: u8, reg: u16, data: &mut [u8]) -> R<u16> {
        let addr = ((reg as u32) << 16) | u16::from(pos).wrapping_neg() as u32;
        self.datagram(cmd, addr, data)
    }
    fn datagram(&mut self, cmd: u8, addr: u32, data: &mut [u8]) -> R<u16> {
        if data.len() > MAX_DATA {
            return Err(8);
        }
        if now() >= self.end {
            return Err(6);
        }
        self.idx = self.idx.wrapping_add(1);
        let n = data.len();
        let mut tx = [0; 1514];
        let mut rx = [0; 1514];

        let len = frame::encode(&mut tx, phy::MAC, self.idx, cmd, addr, n);
        tx[26..26 + n].copy_from_slice(data);
        genet::send(&tx[..len])?;
        let end = self.end.min(now() + 80_000_000);
        while now() < end {
            let size = genet::receive(&mut rx)?;
            if let Some(wc) = frame::response(&rx[..size], &tx, n) {
                if now() >= end {
                    return Err(6);
                }
                data.copy_from_slice(&rx[26..26 + n]);
                return Ok(wc);
            }
        }
        Err(6)
    }
    fn read(&mut self, p: u8, r: u16, b: &mut [u8]) -> R<()> {
        b.fill(0);
        if self.wire(1, p, r, b)? == 1 {
            Ok(())
        } else {
            Err(5)
        }
    }
    fn write(&mut self, p: u8, r: u16, b: &mut [u8]) -> R<()> {
        if self.wire(2, p, r, b)? == 1 {
            Ok(())
        } else {
            Err(5)
        }
    }
    fn word(&mut self, p: u8, r: u16) -> R<u16> {
        let mut b = [0; 2];
        self.read(p, r, &mut b)?;
        Ok(u(&b))
    }
    fn sii_wait(&mut self, p: u8) -> R<()> {
        loop {
            let v = self.word(p, 0x502)?;
            if v & 0x8000 == 0 {
                return if v & 0x7800 == 0 { Ok(()) } else { Err(10) };
            }
            sleep_until(now() + 100_000)
        }
    }
    fn sii(&mut self, p: u8, a: u16) -> R<[u8; 4]> {
        self.sii_wait(p)?;
        self.write(p, 0x502, &mut [0, 1, a as u8, (a >> 8) as u8, 0, 0])?;
        sleep_until(now() + 250_000);
        self.sii_wait(p)?;
        let mut b = [0; 4];
        self.read(p, 0x508, &mut b)?;
        Ok(b)
    }
    fn info(&mut self, p: u8, b: &mut [u8]) -> R<()> {
        self.read(p, 0x10, &mut b[..4])?;
        self.read(p, 8, &mut b[22..24])?;
        for i in 0..4 {
            b[4 + 4 * i..8 + 4 * i].copy_from_slice(&self.sii(p, 8 + i as u16 * 2)?)
        }
        b[20..22].copy_from_slice(&self.sii(p, 0x1c)?[..2]);
        Ok(())
    }
    fn setup(&mut self, p: u8) -> R<()> {
        if u(&self.sii(p, 0x1c)?) == 0 {
            return Ok(());
        }
        let a = self.sii(p, 0x18)?;
        let b = self.sii(p, 0x1a)?;
        if !coe::mailbox(u(&a), u(&a[2..]))
            || !coe::mailbox(u(&b), u(&b[2..]))
            || (u(&a) as u32 + (u(&a[2..]) as u32) > u(&b) as u32
                && u(&b) as u32 + u(&b[2..]) as u32 > u(&a) as u32)
        {
            return Err(11);
        }
        for (reg, cfg, ctrl) in [(0x800, a, 0x26), (0x808, b, 0x22)] {
            let mut sm = [0, 0, 0, 0, ctrl, 0, 1, 0];
            sm[..4].copy_from_slice(&cfg);
            self.write(p, reg, &mut sm)?
        }
        Ok(())
    }
    fn scalar(&mut self, p: u8, index: u16, sub: u8) -> R<u32> {
        let mut b = [0; 5];
        self.sdo(p, (index as u32) << 8 | (sub as u32) << 24, false, &mut b)?;
        Ok(u32::from_le_bytes(b[1..].try_into().unwrap()))
    }
    fn sii_bits(&mut self, p: u8, map: u16) -> R<u32> {
        let mut a = 0x40u16;
        let wanted = if map < 0x1a00 { 51 } else { 50 };
        for _ in 0..64 {
            let cat = self.sii(p, a)?;
            let len = u(&cat[2..]);
            if u(&cat) == 0xffff {
                return Err(14);
            }
            a = a.checked_add(2).ok_or(14u64)?;
            let end = a.checked_add(len).ok_or(14u64)?;
            if u(&cat) == wanted {
                while end - a >= 4 {
                    let desc = self.sii(p, a)?;
                    let count = u16::from(desc[2]);
                    if (end - a) / 4 < count + 1 {
                        return Err(14);
                    }
                    if u(&desc) == map {
                        let mut bits = 0;
                        for j in 0..count {
                            bits += self.sii(p, a + 6 + j * 4)?[1] as u32
                        }
                        if bits == 0 {
                            return Err(14);
                        }
                        return Ok(bits);
                    }
                    a += 4 * (count + 1);
                }
            }
            a = end;
        }
        Err(14)
    }
    fn pdo_bytes(&mut self, p: u8, assignment: u16) -> R<u16> {
        let count = self.scalar(p, assignment, 0)?;
        if count > 32 {
            return Err(11);
        }
        let mut bits = 0u32;
        for sub in 1..=count {
            let map = self.scalar(p, assignment, sub as u8)?;
            if !(0x1600..=0x1bff).contains(&map) {
                return Err(11);
            }
            let n = match self.scalar(p, map as u16, 0) {
                Ok(n) => n,
                Err(e) if e >= 0x05000000 => {
                    bits += self.sii_bits(p, map as u16)?;
                    continue;
                }
                Err(e) => return Err(e),
            };
            if n > 255 {
                return Err(11);
            }
            for i in 1..=n {
                let size = self.scalar(p, map as u16, i as u8)? & 255;
                if size == 0 {
                    return Err(11);
                }
                bits += size
            }
        }
        if bits > 8192 {
            return Err(11);
        }
        Ok(bits.div_ceil(8) as u16)
    }
    fn fixed_sizes(&mut self, p: u8) -> R<Option<[u16; 2]>> {
        let id = [
            u32::from_le_bytes(self.sii(p, 8)?),
            u32::from_le_bytes(self.sii(p, 10)?),
            u32::from_le_bytes(self.sii(p, 12)?),
        ];
        if id != fixed::ID {
            return Ok(None);
        }
        if self.scalar(p, 0x1c12, 0)? != 1 || self.scalar(p, 0x1c13, 0)? != 1 {
            return Ok(None);
        }
        let maps = [self.scalar(p, 0x1c12, 1)?, self.scalar(p, 0x1c13, 1)?];
        Ok(fixed::sizes(id, maps))
    }
    fn prepare_safe(&mut self, p: u8) -> R<()> {
        if u(&self.sii(p, 0x1c)?) & 4 == 0 {
            return Ok(());
        }
        let mut off = 0x40u16;
        for _ in 0..64 {
            let cat = self.sii(p, off)?;
            let len = u(&cat[2..]);
            if u(&cat) == 0xffff {
                return Err(14);
            }
            off = off.checked_add(2).ok_or(14u64)?;
            if u(&cat) == 41 {
                if len < 16 || off > 0xffef {
                    return Err(14);
                }
                let profile = self.fixed_sizes(p)?;
                let mut configs = [[0; 8]; 2];
                let mut m = [0; 16];
                self.read(p, 0x800, &mut m)?;
                let mut ranges = [(0u32, 0u32); 4];
                for i in 0..2 {
                    let r = &m[i * 8..];
                    let start = u(r) as u32;
                    ranges[i] = (start, start + u(&r[2..]) as u32)
                }
                for i in 0..2 {
                    let a = off + 8 + i as u16 * 4;
                    let hdr = self.sii(p, a)?;
                    let flags = self.sii(p, a + 2)?;
                    if flags[3] != 3 + i as u8 || flags[0] & 15 != if i == 0 { 4 } else { 0 } {
                        return Err(15);
                    }
                    let size = if let Some(sizes) = profile {
                        sizes[i]
                    } else {
                        self.pdo_bytes(p, 0x1c12 + i as u16)?
                    };
                    let start = u(&hdr) as u32;
                    let end = start + 3 * size as u32;
                    if start < 0x1000
                        || end > 65536
                        || ranges[..2 + i]
                            .iter()
                            .any(|&(lo, hi)| start < hi && end > lo)
                    {
                        return Err(16);
                    }
                    ranges[2 + i] = (start, end);
                    let [lo, hi] = size.to_le_bytes();
                    configs[i] = [hdr[0], hdr[1], lo, hi, flags[0], 0, u8::from(size != 0), 0];
                }
                for (i, cfg) in configs.iter_mut().enumerate() {
                    self.write(p, 0x810 + i as u16 * 8, cfg)?
                }
                return Ok(());
            }
            off = off.checked_add(len).ok_or(14u64)?;
        }
        Err(14)
    }
    fn transition(&mut self, p: u8, target: BusState) -> R<()> {
        let raw = self.word(p, 0x130)?;
        if raw == target as u16 {
            return Ok(());
        }
        if target != BusState::Init && raw & 16 != 0 {
            return Err(13);
        }
        if raw == 1 && target == BusState::PreOp {
            // INIT only, before mailbox setup. Never overwrite live PRE-OP mappings.
            self.reset_fmmus(p)?;
            self.ctr[p as usize] = [0; 2];
            self.setup(p)?
        }
        if target == BusState::SafeOp && !matches!(raw, 2 | 8) {
            return Err(13);
        }
        if target == BusState::SafeOp && raw == 2 {
            self.prepare_safe(p)?
        }
        let mut ctl = [target as u8 | if raw & 16 != 0 { 16 } else { 0 }, 0];
        self.write(p, 0x120, &mut ctl)?;
        loop {
            let v = self.word(p, 0x130)?;
            if v == target as u16 {
                return Ok(());
            }
            if v & 16 != 0 && !(target == BusState::Init && raw & 16 != 0) {
                return Err(0x10000 | self.word(p, 0x134)? as u64);
            }
            sleep_until(now() + 1_000_000)
        }
    }
    fn sdo(&mut self, p: u8, a: u32, down: bool, out: &mut [u8]) -> R<()> {
        if !matches!(self.word(p, 0x130)?, 2 | 4) {
            return Err(13);
        }
        let mut sm = [0; 16];
        self.read(p, 0x800, &mut sm)?;
        let (tx, nt, rx, nr) = (u(&sm), u(&sm[2..]), u(&sm[8..]), u(&sm[10..]));
        if !coe::mailbox(tx, nt)
            || !coe::mailbox(rx, nr)
            || sm[6] & 1 == 0
            || sm[14] & 1 == 0
            || sm[4] & 15 != 6
            || sm[12] & 15 != 2
        {
            return Err(11);
        }
        if sm[5] & 8 != 0 || sm[13] & 8 != 0 {
            return Err(2);
        }
        let mut buf = [0; 1024];
        let index = (a >> 8) as u16;
        let sub = (a >> 24) as u8;
        let txctr = self.ctr[p as usize][0] % 7 + 1;
        self.ctr[p as usize][0] = txctr;
        coe::request(&mut buf, txctr, index, sub, if down { out } else { &[] });
        self.write(p, tx, &mut buf[..nt as usize])?;
        loop {
            if self.word(p, 0x80d)? & 8 != 0 {
                break;
            }
            sleep_until(now() + 250_000)
        }
        self.read(p, rx, &mut buf[..nr as usize])?;
        let prev = self.ctr[p as usize][1];
        self.ctr[p as usize][1] = (buf[5] >> 4) & 7;
        let result = coe::response(&buf[..nr as usize], prev, index, sub, down, out);
        if result == Err(9) {
            tempori::write(b"CoE header ");
            for &v in &buf[..12] {
                let h = b"0123456789abcdef";
                tempori::write(&[h[(v >> 4) as usize], h[(v & 15) as usize]])
            }
            tempori::write(b"\n");
        }
        result
    }
    fn call(&mut self, page: *mut u8, word: u64, c: &mut Cycle, chain: &mut Chain) -> R<u16> {
        let op = word as u8;
        let a = (word >> 8) as u32;
        let p = a as u8;
        let n = (word >> 40) as usize;
        if !allowed(op, a, n) {
            return Err(8);
        }
        self.end = now() + 1_500_000_000;
        let mut buf = [0; HEADER + IMAGE];
        let b = &mut buf[..n];
        let mut wc = 1;
        if c.active && !matches!(op, SNAPSHOT | PUBLISH | END) {
            return Err(2);
        }
        if chain.active
            && !matches!(
                op,
                CHAIN_GET | CHAIN_DIAG | CHAIN_PUT | CHAIN_PUT_FOR | CHAIN_STOP
            )
        {
            return Err(2);
        }
        match op {
            CHAIN_START | CHAIN_GET | CHAIN_DIAG | CHAIN_PUT | CHAIN_PUT_FOR | CHAIN_STOP => {
                if matches!(op, CHAIN_START | CHAIN_PUT | CHAIN_PUT_FOR) {
                    core::sync::atomic::fence(core::sync::atomic::Ordering::Acquire);
                    unsafe { core::ptr::copy_nonoverlapping(page, b.as_mut_ptr(), n) }
                }
                self.chain_call(chain, op, b)?
            }
            LONG_READ | LONG_WRITE => {
                if op == LONG_WRITE {
                    core::sync::atomic::fence(core::sync::atomic::Ordering::Acquire);
                    unsafe { core::ptr::copy_nonoverlapping(page, b.as_mut_ptr(), n) }
                }
                self.long_sdo(p, a, op == LONG_WRITE, b)?
            }
            INPUT_ONLY => {
                let mut r = Cycle::default();
                self.prepare_input(&mut r, false)?;
                b[..44].copy_from_slice(&r.input.0);
                b[44] = r.size as u8;
            }
            BEGIN => self.begin(c)?,
            END if c.active => self.stop_cycle(c)?,
            SNAPSHOT if c.active => {
                b[..8].copy_from_slice(&c.seq.to_le_bytes());
                b[8..16].copy_from_slice(&c.last.to_le_bytes());
                b[16..20].copy_from_slice(&c.missed.to_le_bytes());
                b[20..22].copy_from_slice(&c.wkc[0].to_le_bytes());
                b[22..24].copy_from_slice(&c.wkc[1].to_le_bytes());
                b[112] = c.size as u8;
                b[24..68].copy_from_slice(&c.input.0);
                b[68..112].copy_from_slice(&c.output.0);
            }
            PUBLISH if c.active => {
                core::sync::atomic::fence(core::sync::atomic::Ordering::Acquire);
                unsafe { core::ptr::copy_nonoverlapping(page, b.as_mut_ptr(), 44) }
                if !cycle::matches_size(b, c.size) || now() >= c.expires {
                    return Err(8);
                }
                c.output.0.copy_from_slice(b);
                c.expires = now() + LEASE;
            }
            SNAPSHOT | PUBLISH | END => return Err(17),
            SCAN | 7 => wc = self.wire(7, 0, 0x130, b)?,
            STATUS => self.read(p, 0x130, b)?,
            INFO => self.info(p, b)?,
            SET => {
                let state = BusState::try_from(p)?;
                wc = self.wire(7, 0, 0x130, &mut [0; 2])?;
                if !(1..=255).contains(&wc) {
                    return Err(5);
                }
                for i in 0..wc as u8 {
                    self.transition(i, state)?
                }
                for i in 0..wc as u8 {
                    if self.word(i, 0x130)? != state as u16 {
                        return Err(13);
                    }
                }
            }
            UPLOAD | DOWNLOAD => {
                if op == DOWNLOAD {
                    core::sync::atomic::fence(core::sync::atomic::Ordering::Acquire);
                    unsafe { core::ptr::copy_nonoverlapping(page, b.as_mut_ptr(), n) }
                }
                self.sdo(p, a, op == DOWNLOAD, b)?
            }
            _ => return Err(8),
        }
        unsafe { core::ptr::copy_nonoverlapping(b.as_ptr(), page.add(2048), n) }
        core::sync::atomic::fence(core::sync::atomic::Ordering::Release);
        Ok(wc)
    }
}
use cycle::{Cycle, LEASE, PERIOD};
impl Master {
    fn tick(&mut self, c: &mut Cycle) -> R<()> {
        let t = now();
        if t >= c.expires {
            return Err(17);
        }
        self.end = t + 5_000_000;
        c.input.0.fill(0);
        c.wkc[0] = self.wire(1, 0, c.tx, &mut c.input.0[..c.size])?;
        if c.wkc[0] != 1 {
            return Err(5);
        }
        if cycle::powered(&c.input.0) {
            return Err(18);
        }
        if self.word(0, 0x130)? != 8 {
            return Err(19);
        }
        let mut out = c.output.0;
        c.wkc[1] = self.wire(2, 0, c.rx, &mut out[..c.size])?;
        if c.wkc[1] != 1 {
            return Err(5);
        }
        c.seq += 1;
        c.last = now();
        c.next += PERIOD;
        if c.next <= c.last {
            c.missed += 1;
            c.next = c.last + PERIOD
        }
        Ok(())
    }
    pub fn stop_cycle(&mut self, c: &mut Cycle) -> R<()> {
        c.active = false;
        c.output.0.fill(0);
        self.end = now() + 20_000_000;
        let zero = self.write(0, c.rx, &mut [0; 44][..c.size]);
        let res = self.transition(0, BusState::SafeOp);
        if res.is_err() {
            self.end = now() + 20_000_000;
            let _ = self.transition(0, BusState::Init);
            tempori::write(b"ec: SAFE-OP unconfirmed, requested INIT\n");
        }
        res.and(zero)
    }
    fn prepare_input(&mut self, c: &mut Cycle, cycle: bool) -> R<()> {
        if c.active || self.wire(7, 0, 0x130, &mut [0; 2])? != 1 || self.word(0, 0x130)? != 4 {
            return Err(13);
        }
        let profile = self.fixed_sizes(0).map_err(|e| 0x20000 | e)?;
        let mut sm = [0; 16];
        self.read(0, 0x810, &mut sm)?;
        let rx = u(&sm);
        let tx = u(&sm[8..]);
        let size = u(&sm[2..]) as usize;
        let mut check = [0; 32];
        self.read(0, 0x800, &mut check)?;
        for i in [0, 1, 2, 3, 4, 6, 8, 9, 10, 11, 12, 14] {
            if sm[i] != check[i + 16] {
                return Err(11);
            }
        }
        for i in [0, 8] {
            let a = u(&check[i..]) as u32;
            let end = a + u(&check[i + 2..]) as u32;
            for r in [rx as u32, tx as u32] {
                if a < r + 3 * size as u32 && end > r {
                    return Err(11);
                }
            }
        }
        if !fixed::permits(profile, size, cycle)
            || u(&sm[10..]) as usize != size
            || rx < 4096
            || tx < 4096
            || rx.abs_diff(tx) < 132
            || rx.max(tx) > 65404
            || sm[4] & 15 != 4
            || sm[12] & 15 != 0
            || sm[6] & 1 == 0
            || sm[14] & 1 == 0
        {
            return Err(11);
        }
        *c = Cycle {
            size,
            rx,
            tx,
            ..Cycle::default()
        };
        self.read(0, tx, &mut c.input.0[..size])?;
        if size == 40 {
            if fixed::feedback(&c.input.0[..size])
                .ok_or(11u64)?
                .iter()
                .any(|a| a.status & 4 != 0)
            {
                return Err(18);
            }
        } else if cycle::powered(&c.input.0) {
            return Err(18);
        }
        Ok(())
    }
    fn begin(&mut self, c: &mut Cycle) -> R<()> {
        self.prepare_input(c, true)?;
        let (rx, tx, size) = (c.rx, c.tx, c.size);

        if size == 44 {
            c.output.0[..8].copy_from_slice(&c.input.0[..8]);
            c.output.0[16..24].copy_from_slice(&c.input.0[8..16]);
        }
        let result = (|| -> R<()> {
            self.end = now() + 150_000_000;
            let mut out = c.output.0;
            self.write(0, rx, &mut out[..size])?;
            self.write(0, 0x120, &mut [8, 0])?;
            loop {
                let al = self.word(0, 0x130)?;
                if al == 8 {
                    break;
                }
                if al != 4 {
                    return Err(0x10000 | self.word(0, 0x134)? as u64);
                }
                self.read(0, tx, &mut c.input.0[..size])?;
                if cycle::powered(&c.input.0) {
                    return Err(18);
                }
                self.write(0, rx, &mut c.output.0.clone()[..size])?;
                sleep_until(now() + 500_000)
            }
            c.next = now();
            c.expires = c.next + LEASE;
            self.tick(c)?;
            c.active = true;
            Ok(())
        })();
        if result.is_err() {
            let _ = self.stop_cycle(c);
        }
        result
    }
    pub fn session(&mut self, peer: u64, page: *mut u8) {
        let mut c = Cycle::default();
        let mut chain = Chain::new();
        loop {
            if chain.active && now() >= chain.next.min(chain.expires) {
                if let Err(e) = self.chain_tick(&mut chain) {
                    let _ = self.chain_shutdown(&mut chain, e);
                }
            }
            if c.active && now() >= c.next {
                if let Err(e) = self.tick(&mut c) {
                    tempori::write(if e == 17 {
                        b"ec: lease expired\n"
                    } else {
                        b"ec: cyclic bus fault\n"
                    });
                    let _ = self.stop_cycle(&mut c);
                }
            }
            let word = match recv(
                peer,
                if chain.active {
                    chain.next.min(chain.expires)
                } else if c.active {
                    c.next
                } else {
                    u64::MAX
                },
            ) {
                Ok(v) => v,
                Err(6) if chain.active || c.active => continue,
                _ => break,
            };
            let reply = self
                .call(page, word, &mut c, &mut chain)
                .map(u64::from)
                .unwrap_or_else(|e| e << 32);
            if send(peer, reply).is_err() {
                break;
            }
        }
        if chain.active {
            let _ = self.chain_shutdown(&mut chain, 17);
        }
        if c.active {
            let _ = self.stop_cycle(&mut c);
        }
    }
}

include!("chain.rs");
include!("sync.rs");
include!("long.rs");
include!("bench.rs");
