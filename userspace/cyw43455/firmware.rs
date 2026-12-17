use super::*;
const FW: &[u8] = include_bytes!(concat!(env!("BIRD_WIFI_ASSETS"), "/fw"));
const NV: &[u8] = include_bytes!(concat!(env!("BIRD_WIFI_ASSETS"), "/nvram"));
const BASE: u32 = 0x198000;
pub(super) fn get(a: u32) -> R<u32> {
    let mut b = [0; 4];
    backplane(a, &mut b, false)?;
    Ok(u32::from_le_bytes(b))
}
pub(super) fn put(a: u32, x: u32) -> R<()> {
    backplane(a, &mut x.to_le_bytes(), true)
}
fn reset(wrapper: u32, halt: bool) -> R<()> {
    let io = wrapper + 0x408;
    let rst = wrapper + 0x800;
    put(io, 3 | (get(io)? & 32))?;
    pause(1);
    put(rst, 1)?;
    let end = now() + 25_000_000;
    while get(rst)? & 1 == 0 {
        if now() >= end {
            return Err(39);
        }
        pause(1)
    }
    put(io, if halt { 35 } else { 3 })?;
    let end = now() + 50_000_000;
    loop {
        put(rst, 0)?;
        pause(1);
        if get(rst)? & 1 == 0 {
            break;
        }
        if now() >= end {
            return Err(40);
        }
    }
    put(io, if halt { 33 } else { 1 })?;
    pause(1);
    Ok(())
}
fn cores() -> R<(u32, u32, u32)> {
    let rom = get(0x180000fc)?;
    log(b"EROM ", rom);
    if !(0x18000000..0x18110000).contains(&rom) || rom & 4095 != 0 {
        return Err(41);
    }
    let mut buf = [0; 1024];
    backplane(rom, &mut buf, false)?;
    let mut core = 0;
    let mut cr = 0;
    let mut wrap = 0;
    let mut sd = 0;
    let mut it = buf
        .chunks_exact(4)
        .map(|w| u32::from_le_bytes(w.try_into().unwrap()));
    while let Some(v) = it.next() {
        match v & 15 {
            15 => break,
            1 => {
                core = (v >> 8) & 4095;
                it.next();
            }
            5 => {
                let base = v & 0xfffff000;
                if core == 0x83e {
                    if v & 0xc0 == 0 && cr == 0 {
                        cr = base
                    }
                    if v & 0x80 != 0 && wrap == 0 {
                        wrap = base
                    }
                }
                if core == 0x829 && v & 0xc0 == 0 && sd == 0 {
                    sd = base
                }
            }
            _ => (),
        }
    }
    log(b"CR4 ", cr);
    log(b"wrap ", wrap);
    log(b"SDIO ", sd);
    if !(0x18001000..0x18010000).contains(&cr)
        || !(0x18100000..0x18110000).contains(&wrap)
        || !(0x18001000..0x18010000).contains(&sd)
    {
        return Err(42);
    }
    Ok((cr, wrap, sd))
}
fn upload(addr: u32, data: &[u8]) -> R<()> {
    let mut b = [0; 512];
    for (i, p) in data.chunks(512).enumerate() {
        let a = addr + (i * 512) as u32;
        let n = (p.len() + 3) & !3;
        b.fill(0);
        b[..p.len()].copy_from_slice(p);
        backplane(a, &mut b[..n], true)?;
        b.fill(0);
        backplane(a, &mut b[..n], false)?;
        if &b[..p.len()] != p {
            log(b"readback error ", a);
            return Err(43);
        }
    }
    Ok(())
}
pub fn start(pmk: Option<&[u8; 32]>) -> R<()> {
    // Switch both ends to four data lines, clock stopped while changing divisor.
    wr(0, 7, (rd(0, 7)? & !3) | 2)?;
    w(0x28, 0xf02)?;
    w(0x2c, 0xe9041)?;
    w(0x2c, 0xe1001)?;
    until(0x2c, 2, 2)?;
    w(0x2c, 0xe1005)?;
    IDENT.store(false, Relaxed);
    let (cr, wrap, sd) = cores()?;
    reset(wrap, true)?;
    let cap = get(cr + 4)?;
    let mut size = 0;
    for i in 0..(cap & 15) + ((cap >> 4) & 15) {
        put(cr + 64, i)?;
        let v = get(cr + 68)?;
        size += ((v & 127) + 1) * if v & 512 == 0 { 8192 } else { 1024 };
    }
    log(b"TCM bytes ", size);
    if size > 0x100000 || size < (FW.len() + NV.len() + 4) as u32 {
        return Err(44);
    }
    let top = BASE + size;
    upload(BASE, FW)?;
    upload(top - NV.len() as u32, NV)?;
    write(b"cyw43455: firmware and NVRAM readback OK\n");
    put(sd + 0x20, !0)?;
    put(0, u32::from_le_bytes(FW[..4].try_into().unwrap()))?;
    reset(wrap, false)?;
    wr(1, 0x1000e, 0x10)?;
    let end = now() + 600_000_000;
    while rd(1, 0x1000e)? & 0x80 == 0 {
        if now() >= end {
            return Err(45);
        }
        pause(2)
    }
    wr(0, 0x210, 0)?;
    wr(0, 0x211, 2)?;
    put(sd + 0x48, 4 << 16)?;
    wr(0, 2, 6)?;
    let end = now() + 600_000_000;
    while rd(0, 3)? & 4 == 0 {
        if now() >= end {
            return Err(46);
        }
        pause(2)
    }
    put(sd + 0x24, 0xf0)?;
    let end = now() + 500_000_000;
    loop {
        if let Some(v) = mail(sd, get(sd + 0x20)?)? {
            log(b"cyw43455: mailbox ", v);
            if v & 2 != 0 {
                return super::control::check(sd, pmk);
            }
        }
        if now() >= end {
            log(b"mail timeout ", get(sd + 0x4c)?);
            return Err(47);
        }
        pause(2)
    }
}
pub fn mail(sd: u32, status: u32) -> R<Option<u32>> {
    if status & 0x80 == 0 {
        return Ok(None);
    }
    put(sd + 0x20, 0x80)?;
    let data = get(sd + 0x4c)?;
    put(sd + 0x40, 2)?;
    if data & 0x10 != 0 {
        return Err(63);
    }
    Ok(Some(data))
}
