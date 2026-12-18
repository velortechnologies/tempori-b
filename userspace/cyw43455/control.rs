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
        self.poll(b, false)
    }
    fn poll(&self, b: &mut [u8], quiet: bool) -> R<usize> {
        let end = now() + 400_000_000;
        loop {
            let status = firmware::get(self.sd + 0x20)?;
            firmware::mail(self.sd, status)?;
            if status & (0x40 | (1 << 23)) != 0 {
                firmware::put(self.sd + 0x20, 0x40)?;
                break;
            }
            if quiet && tempori::process::poll_signal(2).is_ok() {
                return Err(54);
            }
            if now() >= end {
                if quiet {
                    return Err(54);
                }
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
pub fn check(sd: u32, pmk: Option<&[u8; 32]>) -> R<()> {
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
    write(b"cyw43455: SDPCM control, unicast MAC OK\n");
    clm(&mut bus)?;
    write(b"cyw43455: CLM OK\n");
    if let Some(key) = pmk {
        join(&mut bus, key)?;
        return online(&mut bus, mac);
    }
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
fn join(bus: &mut Bus, key: &[u8; 32]) -> R<()> {
    let country = *b"CZ\0\0\xff\xff\xff\xffCZ\0\0";
    let mut c = [0; 20];
    c[..8].copy_from_slice(b"country\0");
    c[8..].copy_from_slice(&country);
    bus.ctl(263, true, &c, &mut []).map_err(|_| 70u64)?;
    let mut events = [0u8; 32];
    events[..12].copy_from_slice(b"event_msgs\0\0");
    for e in [0, 3, 7, 16, 46] {
        events[11 + e / 8] |= 1 << (e % 8)
    }
    bus.ctl(263, true, &events[..27], &mut [])
        .map_err(|_| 71u64)?;
    for (cmd, x) in [(2, 0u32), (20, 1), (22, 0), (134, 4), (165, 128)] {
        bus.ctl(cmd, true, &x.to_le_bytes(), &mut [])
            .map_err(|_| 100 + cmd as u64)?;
    }
    bus.ctl(263, true, b"sup_wpa\0\x01\0\0\0", &mut [])
        .map_err(|_| 72u64)?;
    let mut pmk = [0; 68];
    pmk[0] = 32;
    pmk[4..36].copy_from_slice(key);
    let res = bus.ctl(268, true, &pmk, &mut []);
    for x in &mut pmk {
        unsafe { core::ptr::write_volatile(x, 0) }
    }
    res.map_err(|_| 73u64)?;
    associate(bus)
}
fn associate(bus: &mut Bus) -> R<()> {
    let mut ssid = [0; 36];
    let name = option_env!("BIRD_WIFI_SSID").unwrap_or("").as_bytes();
    if name.is_empty() || name.len() > 32 {
        return Err(74);
    }
    ssid[..4].copy_from_slice(&(name.len() as u32).to_le_bytes());
    ssid[4..4 + name.len()].copy_from_slice(name);
    bus.ctl(26, true, &ssid, &mut []).map_err(|_| 74u64)?;
    write(b"cyw43455: joining\n");
    let end = now() + 15_000_000_000;
    let mut b = [0; 1536];
    while now() < end {
        let n = match bus.receive(&mut b) {
            Ok(n) => n,
            Err(54) => continue,
            Err(e) => return Err(e),
        };
        if b[5] & 15 != 1 {
            continue;
        }
        let off = b[7] as usize;
        if off + 4 > n {
            continue;
        }
        let pos = off + 4 + 4 * b[off + 3] as usize;
        if pos + 38 > n || b[pos + 12..pos + 14] != [0x88, 0x6c] {
            continue;
        }
        let event = u32::from_be_bytes(b[pos + 28..pos + 32].try_into().unwrap());
        let status = u32::from_be_bytes(b[pos + 32..pos + 36].try_into().unwrap());
        log(b"wifi event/status ", event << 16 | status);
        if event == 46 && status == 6 {
            write(b"cyw43455: WPA2 keyed\n");

            return Ok(());
        }
    }
    Err(75)
}

fn online(bus: &mut Bus, mac: [u8; 6]) -> R<()> {
    use tempori::{
        dynamic::{recv, send},
        link::{HEAD, Link},
        shm::{Access::ReadWrite, create},
    };
    let peer = PEER.load(Relaxed);
    let pool = create(9)?;
    let base = pool.map(ReadWrite)?;
    let link = unsafe { Link::new(base) };
    unsafe { core::ptr::copy_nonoverlapping(mac.as_ptr(), base.add(1024), 6) }
    pool.send_to(peer, ReadWrite)?;
    let mut buf = [0; 2048];
    loop {
        if recv(peer, now() + 1_000_000_000)? != 1 {
            return Err(81);
        }
        let (id, n) = link.pop(true)?;
        if n != 0 {
            let f = unsafe { core::slice::from_raw_parts(link.slot(true, id).add(HEAD), n) };
            if f.get(6..12) != Some(mac.as_slice()) {
                return Err(82);
            }
            let size = protocol::wrap(&mut buf, bus.seq, f)?;
            bus.window()?;
            for chunk in buf[..size].chunks_mut(512) {
                xfer(2, 0x8000, chunk, true, true)?;
            }
            bus.seq = bus.seq.wrapping_add(1);
        }
        let len = match bus.poll(&mut buf, true) {
            Ok(n) => {
                if protocol::link_down(&buf[..n]) {
                    write(b"cyw43455: link lost\n");
                    let mut up = false;
                    for delay in [250, 1000, 3000] {
                        pause(delay);
                        match associate(bus) {
                            Ok(()) => {
                                up = true;
                                break;
                            }
                            Err(75) => continue,
                            Err(e) => return Err(e),
                        }
                    }
                    if !up {
                        return Err(75);
                    }
                    send(peer, 2)?;
                    continue;
                }
                if let Some(f) = protocol::data(&buf[..n]) {
                    unsafe {
                        core::ptr::copy_nonoverlapping(
                            f.as_ptr(),
                            link.slot(false, 0).add(HEAD),
                            f.len(),
                        )
                    }
                    f.len()
                } else {
                    0
                }
            }
            Err(54) => 0,
            Err(e) => return Err(e),
        };
        link.push(false, 0, len)?;
        send(peer, 1)?;
    }
}
