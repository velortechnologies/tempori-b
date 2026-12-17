// Exclusive supervisor-selected transport. No ordinary device opcode grants OP.
impl Master {
    fn bench_tick(
        &mut self,
        c: &mut Chain,
        image: [u8; 40],
        alive: &mut impl FnMut(u64, u64) -> bool,
    ) -> R<()> {
        if !alive(c.seq, c.next) || now() >= c.next.min(c.expires) {
            return Err(30);
        }
        c.pending[..40].copy_from_slice(&image);
        c.expires = now() + LEASE_NS;
        sleep_until(c.next);
        self.chain_tick(c)?;
        if c.late as u64 > c.period / 4 || now() >= c.next {
            return Err(27);
        }
        Ok(())
    }
    fn bench_run(
        &mut self,
        c: &mut Chain,
        permit: Option<fixed::bench::Profile>,
        alive: &mut impl FnMut(u64, u64) -> bool,
    ) -> R<i32> {
        use fixed::{
            bench::{Stroke, hold, check_stationary, passive_feedback},
            motion::Sample,
        };
        self.end = now() + 700_000_000;
        if self.wire(7, 0, 0x130, &mut [0; 2])? != 1 || self.word(0, 0x130)? != 2 {
            return Err(13);
        }
        let mut name = [0; SDO_LIMIT + 2];
        self.long_sdo(0, (models::INDEX as u32) << 8, false, &mut name)?;
        if !models::supported(&name[2..2 + u(&name) as usize]) {
            return Err(33);
        }
        let serial = u32::from_le_bytes(self.sii(0, 14)?);
        if self.fixed_sizes(0)? != Some([40, 40])
            || self.scalar(0, 0x2303, 0)? != 3
            || self.scalar(0, 0x6060, 0)? != 8
            || self.scalar(0, 0x6061, 0)? != 8
        {
            return Err(21);
        }
        let us = self.scalar(0, 0x2010, 0)?;
        if us != limits::PERIOD_US {
            return Err(26);
        }
        let period = us * 1000;
        let exp = self.scalar(0, 0x60c2, 2)? as i8;
        let value = self.scalar(0, 0x60c2, 1)?;
        if !(-9..=0).contains(&exp)
            || value.checked_mul(10u32.pow((9 + exp) as u32)) != Some(period)
        {
            return Err(26);
        }
        let a = self.scalar(0, 0x3325, 0)?;
        let b = self.scalar(0, 0x3425, 0)?;
        if !fixed::axis_inactive(a)
            || !fixed::axis_inactive(b)
            || (permit.is_some() && a & 2 == 0)
            || a & 0x10 == 0
        {
            return Err(18);
        }
        if let Some(p) = permit {
            if p.period != period {
                return Err(21);
            }
        }
        let origin = self.scalar(0, 0x6064, 0)? as i32;
        let mut cfg = [0; CONFIG];
        cfg[..4].copy_from_slice(&period.to_le_bytes());
        cfg[4] = 1;
        cfg[5] = 1;
        cfg[6] = 1; // One overlapping LRW per physical TGZD.
        Expected {
            identity: [fixed::ID[0], fixed::ID[1], fixed::ID[2], serial],
            inputs: 40,
            outputs: 40,
            lrw: true,
        }
        .encode((&mut cfg[8..8 + RECORD]).try_into().unwrap());
        let initial = hold(origin);
        c.pending[..40].copy_from_slice(&initial);
        self.chain_prepare(c, &cfg)?;
        if c.operational
            || c.measured != [3, 0]
            || c.expected != [3, 0]
        {
            return Err(31);
        }
        passive_feedback(&c.image[40..80])?;
        // Cross the SYNC0 startup interval before considering an OP request.

        for _ in 0..(120_000_000 / period + 16) {
            self.bench_tick(c, initial, alive)?;
            if c.measured != [3, 0] {
                return Err(31);
            }
            passive_feedback(&c.image[40..80])?;
        }
        let Some(profile) = permit else {
            self.check_watchdogs(c)?;
            // SAFE-OP diagnostic only. Never claim a valid axis position on NotReady.
            check_stationary(&c.image[40..80], origin)?;
            return Ok(origin);
        };
        if c.image[..40] != initial || c.late as u64 > c.period / 4 {
            return Err(27);
        }
        self.checked_op(c)?;
        // AL OP is confirmed. Only disabled hold frames during axis acquisition.
        let mut stable = 0;
        let mut position = None;
        for _ in 0..128 {
            self.bench_tick(c, initial, alive)?;
            match passive_feedback(&c.image[40..80])? {
                None if stable == 0 => continue,
                Some(pos) if pos.abs_diff(origin) <= 2 => {
                    let first = *position.get_or_insert(pos);
                    if pos.abs_diff(first) > 2 {
                        return Err(31);
                    }
                    stable += 1;
                    if stable == 8 {
                        break;
                    }
                }
                _ => return Err(31),
            }
        }
        if stable != 8 {
            return Err(34);
        }
        let origin = position.ok_or(34u64)?;
        let mut stroke = Stroke::new(profile, origin, limits::DISTANCE, limits::TICKS).ok_or(31u64)?;
        for _ in 0..limits::TICKS + 256 {
            let (out, done) = stroke.sample(Sample {
                seq: c.seq,
                stamp: c.stamp,
                now: now(),
                wkc: c.measured,
                input: &c.image[40..80],
            })?;
            self.bench_tick(c, out, alive)?;
            if done {
                let pos = stroke.goal();
                check_stationary(&c.image[40..80], pos)?;
                return Ok(i32::from_le_bytes(c.image[40..44].try_into().unwrap()));
            }
        }
        Err(27)
    }
    pub fn bench(
        &mut self,
        permit: Option<fixed::bench::Profile>,
        mut alive: impl FnMut(u64, u64) -> bool,
    ) -> R<i32> {
        let mut c = Chain::new();
        let result = self.bench_run(&mut c, permit, &mut alive);
        if c.count != 0 {
            self.chain_shutdown(&mut c, result.as_ref().err().copied().unwrap_or(0))?;
        }
        result
    }
}
