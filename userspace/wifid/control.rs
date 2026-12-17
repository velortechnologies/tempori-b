use super::*;
pub struct Bus {
    pub sd: u32,
    seq: u8,
    id: u16,
}
impl Bus {
    pub fn new(sd: u32) -> Self {
        Self { sd, seq: 0, id: 0 }
    }
    fn window(&self) -> R<()> {
        for i in 0..3 {
            wr(
                1,
                0x1000a + i,
                ((self.sd & 0xffff8000) >> (8 + i * 8)) as u8,
            )?
        }
        Ok(())
    }
    fn receive(&self, b: &mut [u8]) -> R<usize> {
        let end = now() + 400_000_000;
        loop {
            let status = firmware::get(self.sd + 0x20)?;
            if status & 0x40 != 0 {
                firmware::put(self.sd + 0x20, 0x40)?;
                break;
            }
            if now() >= end {
                return Err(54);
            }
            pause(1)
        }
        self.window()?;
        xfer(2, 0x8000, &mut b[..12], false, false)?;
        let len = u16::from_le_bytes([b[0], b[1]]) as usize;
        if len < 12 || len > b.len() || u16::from_le_bytes([b[2], b[3]]) != !(len as u16) {
            return Err(55);
        }
        for bytes in b[12..(len + 3) & !3].chunks_mut(512) {
            xfer(2, 0x8000, bytes, false, false)?
        }
        Ok(len)
    }
    pub fn ctl(&mut self, cmd: u32, set: bool, req: &[u8], out: &mut [u8]) -> R<usize> {
        let size = req.len().max(out.len());
        if size > 480 {
            return Err(56);
        }
        let mut buf = [0; 1536];
        let len = (28 + size) as u16;
        buf[0..2].copy_from_slice(&len.to_le_bytes());
        buf[2..4].copy_from_slice(&(!len).to_le_bytes());
        self.id = self.id.wrapping_add(1);
        buf[4] = self.seq;
        self.seq = self.seq.wrapping_add(1);
        buf[7] = 12;
        buf[12..16].copy_from_slice(&cmd.to_le_bytes());
        buf[16..20].copy_from_slice(&(size as u32).to_le_bytes());
        buf[20] = if set { 2 } else { 0 };
        buf[22..24].copy_from_slice(&self.id.to_le_bytes());
        buf[28..28 + req.len()].copy_from_slice(req);
        self.window()?;
        xfer(2, 0x8000, &mut buf[..(len as usize + 3) & !3], true, true)?;
        for _ in 0..6 {
            let n = self.receive(&mut buf)?;
            if let Some(b) = protocol::response(&buf[..n], self.id, cmd)? {
                let k = b.len().min(out.len());
                out[..k].copy_from_slice(&b[..k]);
                return Ok(k);
            }
        }
        Err(57)
    }
}
pub fn check(sd: u32) -> R<()> {
    firmware::put(sd + 0x24, 0xf0)?;
    let mut bus = Bus::new(sd);
    let mut mac = [0; 6];
    if bus.ctl(262, false, b"cur_etheraddr\0", &mut mac)? != 6
        || mac[0] & 1 != 0
        || mac == [0; 6]
        || mac == [0, 0x90, 0x4c, 0xc5, 0x12, 0x38]
        || mac == [0xb8, 0x27, 0xeb, 0x74, 0xf2, 0x6c]
    {
        return Err(58);
    }
    write(b"wifid: SDPCM control, unicast MAC OK\n");
    Ok(())
}
