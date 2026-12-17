impl Ethercat {
    pub fn start_chain(
        &mut self,
        expected: &[Expected],
        period_ns: u32,
        sync0: bool,
    ) -> Result<(), u64> {
        self.start_chain_with_overlap(expected, period_ns, sync0, false)
    }
    pub fn start_chain_with_overlap(
        &mut self, expected: &[Expected], period_ns: u32, sync0: bool, overlap: bool,
    ) -> Result<(), u64> {
        if !(1..=NODES).contains(&expected.len()) {
            return Err(8);
        }
        let mut buf = [0; CONFIG];
        buf[..4].copy_from_slice(&period_ns.to_le_bytes());
        buf[4] = expected.len() as u8;
        buf[5] = sync0 as u8;
        buf[6] = overlap as u8;
        for (e, b) in expected.iter().zip(buf[8..].chunks_exact_mut(RECORD)) {
            e.encode(b.try_into().unwrap())
        }
        self.exchange(CHAIN_START, 0, &mut buf).map(|_| ())
    }
    pub fn chain_status(&mut self) -> Result<ChainStatus, u64> {
        let mut b = [0; HEADER];
        self.exchange(CHAIN_DIAG, 0, &mut b)?;
        Ok(ChainStatus::decode(&b))
    }
    pub fn chain_snapshot(&mut self, image: &mut [u8]) -> Result<ChainStatus, u64> {
        let mut b = [0; HEADER + IMAGE];
        self.exchange(CHAIN_GET, 0, &mut b)?;
        let status = ChainStatus::decode(b[..HEADER].try_into().unwrap());
        let len = status.inputs as usize + status.outputs as usize;
        if !status.active || status.error != 0 || len > IMAGE || image.len() != len {
            return Err(8);
        }
        image.copy_from_slice(&b[HEADER..HEADER + len]);
        Ok(status)
    }
    pub fn chain_publish(&mut self, output: &[u8]) -> Result<(), u64> {
        if output.is_empty() || output.len() > IMAGE {
            return Err(8);
        }
        let mut b = [0; IMAGE];
        b[..output.len()].copy_from_slice(output);
        self.exchange(CHAIN_PUT, 0, &mut b[..output.len()])
            .map(|_| ())
    }
    /// Commit once, before the next tick, for this exact input snapshot.
    pub fn chain_publish_for(&mut self, status: &ChainStatus, output: &[u8]) -> Result<(), u64> {
        if !status.active
            || status.error != 0
            || status.outputs as usize != output.len()
            || output.is_empty()
            || output.len() > IMAGE
        {
            return Err(8);
        }
        let mut b = [0; IMAGE + 16];
        b[..8].copy_from_slice(&status.seq.to_le_bytes());
        b[8..16].copy_from_slice(&status.timestamp_ns.to_le_bytes());
        b[16..16 + output.len()].copy_from_slice(output);
        self.exchange(CHAIN_PUT_FOR, 0, &mut b[..16 + output.len()])
            .map(|_| ())
    }
    pub fn stop_chain(&mut self) -> Result<(), u64> {
        self.exchange(CHAIN_STOP, 0, &mut [0]).map(|_| ())
    }
    pub fn sdo_upload(
        &mut self,
        pos: u8,
        index: u16,
        sub: u8,
        out: &mut [u8],
    ) -> Result<usize, u64> {
        let mut b = [0; SDO_LIMIT + 2];
        self.exchange(
            LONG_READ,
            pos as u32 | (index as u32) << 8 | (sub as u32) << 24,
            &mut b,
        )?;
        let n = u16::from_le_bytes([b[0], b[1]]) as usize;
        if n > out.len() || n > SDO_LIMIT {
            return Err(12);
        }
        out[..n].copy_from_slice(&b[2..2 + n]);
        Ok(n)
    }
    pub fn sdo_download(&mut self, pos: u8, index: u16, sub: u8, data: &[u8]) -> Result<(), u64> {
        if data.len() <= 4 {
            return self.sdo_write(pos, index, sub, data);
        }
        if data.len() > SDO_LIMIT {
            return Err(12);
        }
        let mut b = [0; SDO_LIMIT];
        b[..data.len()].copy_from_slice(data);
        self.exchange(
            LONG_WRITE,
            pos as u32 | (index as u32) << 8 | (sub as u32) << 24,
            &mut b[..data.len()],
        )
        .map(|_| ())
    }
}
