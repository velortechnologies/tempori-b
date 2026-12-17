// SYNC0 for a line of 64-bit DC clocks. Reject unqualified clocks.
impl Master {
    fn sync_check(&mut self, c: &mut Chain) -> R<()> {
        c.diff = 0;
        // ARMW: first clock supplies the reference, other DC stations consume it.
        if self.wire(13, 0, 0x910, &mut [0; 8])? as usize != c.count {
            return Err(26);
        }
        let mut diff = 0;
        for i in 0..c.count {
            c.position = i as u8;
            let mut b = [0; 4];
            self.read(i as u8, 0x92c, &mut b)?;
            diff = diff.max(u32::from_le_bytes(b) & 0x7fff_ffff);
            c.diff = diff;
            if diff > 1000 {
                return Err(26);
            }
        }
        c.position = 255;
        Ok(())
    }
    fn sync_start(&mut self, c: &mut Chain) -> R<()> {
        // Latch all port arrival times on the same broadcast. Port 0 is upstream.
        if self.wire(8, 0, 0x900, &mut [0; 4])? as usize != c.count {
            return Err(26);
        }
        let mut delays = [0u32; NODES];
        let mut offsets = [0u64; NODES];
        let mut previous = 0;
        let mut reference = 0;
        for i in 0..c.count {
            let p = i as u8;
            c.position = p;
            let mut ports = [0; 8];
            self.read(p, 0x900, &mut ports)?;
            let dt = if i + 1 == c.count {
                0
            } else {
                u32::from_le_bytes(ports[4..].try_into().unwrap())
                    .wrapping_sub(u32::from_le_bytes(ports[..4].try_into().unwrap()))
            };
            if dt > 10_000_000 {
                return Err(26);
            }
            if i > 0 {
                if previous <= dt {
                    return Err(26);
                }
                delays[i] = delays[i - 1] + (previous - dt) / 2;
            }
            previous = dt;
            let mut latched = [0; 8];
            self.read(p, 0x918, &mut latched)?;
            let t = u64::from_le_bytes(latched);
            if t == 0 {
                return Err(26);
            }
            if i == 0 {
                reference = t
            }
            offsets[i] = reference.wrapping_add(delays[i] as u64).wrapping_sub(t);
        }
        for i in 0..c.count {
            let p = i as u8;
            c.position = p;
            self.write(p, 0x920, &mut offsets[i].to_le_bytes())?;
            self.write(p, 0x928, &mut delays[i].to_le_bytes())?;
        }
        let mut good = 0;
        for _ in 0..128 {
            match self.sync_check(c) {
                Ok(()) => {
                    good += 1;
                    if good == 4 {
                        break;
                    }
                }
                Err(26) if c.diff > 1000 => good = 0,
                Err(e) => return Err(e),
            }
            sleep_until(now() + 250_000)
        }
        if good < 4 {
            return Err(26);
        }
        let mut time = [0; 8];
        self.read(0, 0x910, &mut time)?;
        let ref_ns = u64::from_le_bytes(time);
        if ref_ns == 0 {
            return Err(26);
        }
        let start = ref_ns
            .checked_add(100_000_000)
            .and_then(|v| v.div_ceil(c.period).checked_mul(c.period))
            .ok_or(26u64)?;
        for i in 0..c.count {
            let p = i as u8;
            c.position = p;
            self.write(p, 0x981, &mut [0])?;
            self.write(p, 0x980, &mut [0])?;
            self.write(p, 0x990, &mut start.to_le_bytes())?;
            self.write(p, 0x9a0, &mut (c.period as u32).to_le_bytes())?;
            self.read(p, 0x990, &mut time)?;
            let mut period = [0; 4];
            self.read(p, 0x9a0, &mut period)?;
            if u64::from_le_bytes(time) != start || u32::from_le_bytes(period) as u64 != c.period {
                return Err(26);
            }
            self.write(p, 0x981, &mut [3])?;
            let mut on = [0];
            self.read(p, 0x981, &mut on)?;
            if on[0] & 3 != 3 {
                return Err(26);
            }
        }
        self.read(0, 0x910, &mut time)?;
        if u64::from_le_bytes(time) >= start {
            return Err(26);
        }
        c.position = 255;
        Ok(())
    }
}
