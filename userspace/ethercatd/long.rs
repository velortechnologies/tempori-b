struct Mail {
    pos: u8,
    tx: u16,
    rx: u16,
    nt: usize,
    nr: usize,
    key: [u8; 3],
}
impl Master {
    fn post(&mut self, m: &Mail, b: &mut [u8; 1024], size: usize) -> R<usize> {
        let p = m.pos;
        if size > m.nt || size < 16 {
            return Err(12);
        }
        if self.word(p, 0x805)? & 8 != 0 || self.word(p, 0x80d)? & 8 != 0 {
            return Err(2);
        }
        let ctr = self.ctr[p as usize][0] % 7 + 1;
        self.ctr[p as usize][0] = ctr;
        b[..2].copy_from_slice(&((size - 6) as u16).to_le_bytes());
        b[5] = 3 | ctr << 4;
        b[7] = 0x20;
        self.write(p, m.tx, &mut b[..m.nt])?;
        while self.word(p, 0x80d)? & 8 == 0 {
            sleep_until(now() + 250_000)
        }
        self.read(p, m.rx, &mut b[..m.nr])?;
        let n = u(b) as usize + 6;
        let count = b[5] >> 4;
        if n > m.nr || n < 9 || b[5] & 0x8f != 3 || count == 0 || count == self.ctr[p as usize][1] {
            return Err(9);
        }
        self.ctr[p as usize][1] = count;
        if b[8] == 0x80 && matches!(b[7] >> 4, 2 | 3) && n >= 16 && b[9..12] == m.key {
            return Err((u32::from_le_bytes(b[12..16].try_into().unwrap()) as u64).max(1));
        }
        if b[7] >> 4 != 3 {
            return Err(9);
        }
        Ok(n)
    }
    fn long_sdo(&mut self, p: u8, a: u32, down: bool, out: &mut [u8]) -> R<()> {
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
            || (tx as u32 + nt as u32 > rx as u32 && rx as u32 + nr as u32 > tx as u32)
        {
            return Err(11);
        }
        let m = Mail {
            pos: p,
            tx,
            rx,
            nt: nt as usize,
            nr: nr as usize,
            key: [(a >> 8) as u8, (a >> 16) as u8, (a >> 24) as u8],
        };
        let mut b = [0; 1024];
        b[9..12].copy_from_slice(&m.key);
        let mut toggle = 0;
        if down {
            let mut offset = out.len().min(m.nt - 16);
            b[8] = 0x21;
            b[12..16].copy_from_slice(&(out.len() as u32).to_le_bytes());
            b[16..16 + offset].copy_from_slice(&out[..offset]);
            if self.post(&m, &mut b, 16 + offset)? != 16 || b[8] != 0x60 || b[9..12] != m.key {
                return Err(9);
            }
            while offset < out.len() {
                b.fill(0);
                let n = (out.len() - offset).min(m.nt - 9);
                let last = offset + n == out.len();
                b[8] = toggle | last as u8 | ((7usize.saturating_sub(n) as u8) << 1);
                b[9..9 + n].copy_from_slice(&out[offset..offset + n]);
                let len = self.post(&m, &mut b, (9 + n).max(16))?;
                if !matches!(len, 9 | 16) || b[8] != (0x20 | toggle) {
                    return Err(9);
                }
                offset += n;
                toggle ^= 0x10;
            }
        } else {
            b[8] = 0x40;
            let n = self.post(&m, &mut b, 16)?;
            if n < 16 || b[9..12] != m.key {
                return Err(9);
            }
            let size = match b[8] {
                0x43 | 0x47 | 0x4b | 0x4f => {
                    let size = 4 - ((b[8] >> 2) & 3) as usize;
                    out[2..2 + size].copy_from_slice(&b[12..12 + size]);
                    size
                }
                0x41 => {
                    let size = u32::from_le_bytes(b[12..16].try_into().unwrap()) as usize;
                    let mut offset = n - 16;
                    if size > SDO_LIMIT || offset > size {
                        return Err(12);
                    }
                    out[2..2 + offset].copy_from_slice(&b[16..n]);
                    while offset < size {
                        b.fill(0);
                        b[8] = 0x60 | toggle;
                        let n = self.post(&m, &mut b, 16)?;
                        if b[8] & 0xf0 != toggle {
                            return Err(9);
                        }
                        let last = b[8] & 1 != 0;
                        let pad = ((b[8] >> 1) & 7) as usize;
                        if pad != 0 && (!last || n != 16) {
                            return Err(9);
                        }
                        let k = n - 9 - pad;
                        if k == 0 || offset + k > size || last != (offset + k == size) {
                            return Err(9);
                        }
                        out[2 + offset..2 + offset + k].copy_from_slice(&b[9..9 + k]);
                        offset += k;
                        toggle ^= 0x10;
                    }
                    size
                }
                _ => return Err(9),
            };
            out[..2].copy_from_slice(&(size as u16).to_le_bytes())
        }
        Ok(())
    }
}
