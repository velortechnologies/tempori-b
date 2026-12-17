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
        select_window(self.sd)
    }
    fn receive(&self, b: &mut [u8]) -> R<usize> {
        let end = now() + 400_000_000;
        loop {
            let status = firmware::get(self.sd + 0x20)?;
            firmware::mail(self.sd, status)?;
            if status & (0x40 | (1 << 23)) != 0 {
                firmware::put(self.sd + 0x20, 0x40)?;
                break;
            }
            if now() >= end {
                log(b"sdpcm status ", status);
                log(b"sdpcm mailbox ", firmware::get(self.sd + 0x4c)?);
                log(
                    b"sdpcm fifo ",
                    rd(1, 0x1001b)? as u32 | ((rd(1, 0x1001c)? as u32) << 8),
                );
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
    clm(&mut bus)?;
    write(b"wifid: CLM OK\n");
    Ok(())
}
fn clm(bus: &mut Bus) -> R<()> {
    let blob = include_bytes!(concat!(env!("BIRD_WIFI_ASSETS"), "/clm"));
    let mut packet = [0u8; 472];
    for (i, piece) in blob.chunks(448).enumerate() {
        packet.fill(0);
        packet[..8].copy_from_slice(b"clmload\0");
        let mut flags = 0x1000u16;
        if i == 0 {
            flags |= 2
        }
        if (i + 1) * 448 >= blob.len() {
            flags |= 4
        }
        packet[8..10].copy_from_slice(&flags.to_le_bytes());
        packet[10..12].copy_from_slice(&2u16.to_le_bytes());
        packet[12..16].copy_from_slice(&(piece.len() as u32).to_le_bytes());
        packet[20..20 + piece.len()].copy_from_slice(piece);
        bus.ctl(263, true, &packet[..(20 + piece.len() + 7) & !7], &mut [])?;
    }
    let mut status = [0; 4];
    if bus.ctl(262, false, b"clmload_status\0", &mut status)? != 4 || status != [0; 4] {
        return Err(65);
    }
    Ok(())
}
