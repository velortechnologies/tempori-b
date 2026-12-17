#![no_std]
#![no_main]
#[cfg(wifi_fw)]
mod control;
#[cfg(wifi_fw)]
mod firmware;
mod protocol;
use tempori::{
    dynamic::sleep_until,
    exit,
    header::sdio::{self, read as r},
    process::now,
    write,
};
type R<T> = Result<T, u64>;
fn log(prefix: &[u8], x: u32) {
    let mut m = *b"00000000\n";
    for i in 0..8 {
        m[7 - i] = b"0123456789abcdef"[((x >> (4 * i)) & 15) as usize]
    }
    write(prefix);
    write(&m)
}
fn pause(ms: u64) {
    sleep_until(now() + ms * 1_000_000)
}
// Single-owner controller. Guard slow-clock register writes, never FIFO data.
// Delay only during identification, not the firmware bulk transfer.
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};
static IDENT: AtomicBool = AtomicBool::new(true);
fn w(off: u64, value: u32) -> R<()> {
    sdio::write(off, value)?;
    if off != 0x20 && IDENT.load(Relaxed) {
        let start = now();
        while now().wrapping_sub(start) < 20_000 {
            core::hint::spin_loop();
        }
    }
    Ok(())
}
fn until(off: u64, mask: u32, want: u32) -> R<()> {
    let end = now() + 100_000_000;
    loop {
        let v = r(off)?;
        if off == 0x30 && v & 0xffff8000 != 0 {
            log(b"sdio: error ", v);
            return Err(10);
        }
        if v & mask == want {
            return Ok(());
        }
        if now() >= end {
            log(b"sdio: timeout ", v);
            return Err(6);
        }
    }
}
fn cmd(idx: u32, arg: u32, flags: u32) -> R<u32> {
    until(0x24, if idx == 53 { 3 } else { 1 }, 0)?;
    w(0x30, !0)?;
    w(8, arg)?;
    if IDENT.load(Relaxed) && r(8)? != arg {
        log(b"sdio: argument mismatch CMD ", idx);
        return Err(61);
    }
    w(12, (idx << 24) | flags)?;
    until(0x30, 1, 1)?;
    w(0x30, 1)?;
    let res = r(0x10)?;
    if matches!(idx, 52 | 53) && res & 0xcb00 != 0 {
        log(b"sdio: R5 ", res);
        return Err(11);
    }
    Ok(res)
}
fn rd(f: u8, a: u32) -> R<u8> {
    Ok(cmd(52, protocol::direct(false, f, a, 0)?, 0x1a0000)? as u8)
}
fn wr(f: u8, a: u32, b: u8) -> R<()> {
    cmd(52, protocol::direct(true, f, a, b)?, 0x1a0000)?;
    Ok(())
}
fn xfer(f: u8, a: u32, buf: &mut [u8], tx: bool, inc: bool) -> R<()> {
    let arg = protocol::extended(tx, f, a, buf.len(), inc)?;
    w(4, 0x10000 | buf.len() as u32)?;
    cmd(53, arg, 0x3a0000 | if tx { 0 } else { 16 })?;
    let event = if tx { 16 } else { 32 };
    until(0x30, event, event)?;
    w(0x30, event)?;
    for b in buf.chunks_mut(4) {
        if tx {
            let mut p = [0; 4];
            p[..b.len()].copy_from_slice(b);
            w(32, u32::from_le_bytes(p))?
        } else {
            b.copy_from_slice(&r(32)?.to_le_bytes()[..b.len()])
        }
    }
    until(0x30, 2, 2)?;
    w(0x30, 2)
}
fn select_window(addr: u32) -> R<()> {
    let want = protocol::window_bytes(addr);
    for (i, &byte) in want.iter().enumerate() {
        wr(1, 0x1000a + i as u32, byte)?;
    }
    for (i, &byte) in want.iter().enumerate() {
        let got = rd(1, 0x1000a + i as u32)?;
        if got != byte {
            log(b"sdio: bad window for ", addr);
            log(
                b"sdio: index/want/got ",
                ((i as u32) << 16) | ((byte as u32) << 8) | got as u32,
            );
            return Err(62);
        }
    }
    Ok(())
}
fn backplane(mut addr: u32, mut bytes: &mut [u8], tx: bool) -> R<()> {
    let mut window = None;
    while !bytes.is_empty() {
        if window != Some(addr >> 15) {
            select_window(addr)?;
            window = Some(addr >> 15)
        }
        let n = protocol::chunk(addr, bytes.len()).min(64);
        let (here, rest) = bytes.split_at_mut(n);
        xfer(
            1,
            (if n == 4 { 0x8000 } else { 0 }) | (addr & 0x7fff),
            here,
            tx,
            true,
        )?;
        addr = addr.checked_add(n as u32).ok_or(3u64)?;
        bytes = rest;
    }
    Ok(())
}
fn probe(_pmk: Option<&[u8; 32]>) -> R<()> {
    w(0x34, 0)?;
    w(0x2c, 1 << 24)?;
    until(0x2c, 1 << 24, 0)?;
    sdio::pins()?;
    sdio::power(false)?;
    pause(250);
    sdio::power(true)?;
    pause(250);
    w(0x2c, 1 << 24)?;
    until(0x2c, 1 << 24, 0)?;
    w(0x28, 0xf00)?;
    w(0x34, 0x17f80ff)?;
    // Conservative identification clock, divider 800.
    w(0x2c, 0xe9041)?;
    until(0x2c, 2, 2)?;
    w(0x2c, 0xe9045)?;
    pause(5);
    cmd(0, 0, 0)?;
    let card = cmd(5, 0, 0x20000)?;
    log(b"sdio: OCR ", card);
    let voltage = card & 0xff8000;
    if voltage == 0 || card >> 28 & 7 < 2 {
        return Err(12);
    }
    let end = now() + 1_000_000_000;
    while cmd(5, voltage, 0x20000)? >> 31 == 0 {
        if now() >= end {
            return Err(6);
        }
        pause(5)
    }
    let rca = cmd(3, 0, 0x1a0000)? & 0xffff0000;
    if rca == 0 {
        return Err(13);
    }
    cmd(7, rca, 0x1b0000)?;
    until(0x24, 2, 0)?;
    wr(0, 0x110, 64)?;
    wr(0, 0x111, 0)?;
    wr(0, 2, 2)?;
    let end = now() + 500_000_000;
    while rd(0, 3)? & 2 == 0 {
        if now() >= end {
            return Err(6);
        }
        pause(2)
    }
    wr(1, 0x1000e, 0x28)?;
    let end = now() + 300_000_000;
    while rd(1, 0x1000e)? & 0x40 == 0 {
        if now() >= end {
            return Err(6);
        }
        pause(1)
    }
    wr(1, 0x1000e, 0x21)?;
    pause(3);
    for j in 0..3 {
        wr(1, 0x1000a + j, 0)?;
    }
    pause(1);
    let mut b = [0; 4];
    // Synchronize F1 reads using immutable registers only, never retry writes.
    let mut matched = 0;
    let mut drained = false;
    for _ in 0..8 {
        backplane(0x18000000, &mut b, false)?;
        let mut ptr = [0; 4];
        backplane(0x180000fc, &mut ptr, false)?;
        if u32::from_le_bytes(b) == 0x15264345 && u32::from_le_bytes(ptr) == 0x1810a000 {
            matched += 1;
            if matched == 2 {
                break;
            }
        } else {
            matched = 0;
            log(b"sdio: sync ID ", u32::from_le_bytes(b));
            log(b"sdio: sync EROM ", u32::from_le_bytes(ptr));
            if !drained && u32::from_le_bytes(ptr) == 0x15264345 {
                until(0x24, 3, 0)?;
                log(b"sdio: residual FIFO ", r(32)?);
                drained = true;
            }
            pause(2);
        }
    }
    if matched != 2 {
        return Err(64);
    }
    let chip = u32::from_le_bytes(b);
    log(b"cyw43455: ChipCommon ", chip);
    if chip & 0xffff != 0x4345 {
        return Err(14);
    }
    write(b"cyw43455: BCM4345 family SDIO F1 OK\n");
    #[cfg(wifi_fw)]
    firmware::start(_pmk)?;
    Ok(())
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(args: *const u64) -> ! {
    let mut pmk = [0u8; 32];
    PEER.store(unsafe { args.add(1).read_unaligned() }, Relaxed);
    let join = unsafe { args.read_unaligned() } == 1;
    if join {
        for b in pmk.chunks_mut(8) {
            match tempori::dynamic::recv(0, now() + 1_000_000_000) {
                Ok(v) => b.copy_from_slice(&v.to_be_bytes()),
                Err(e) => exit(e),
            }
        }
    }
    let result = probe(if join { Some(&pmk) } else { None });
    for b in &mut pmk {
        unsafe { core::ptr::write_volatile(b, 0) }
    }
    IDENT.store(true, Relaxed);
    let _ = w(0x34, 0);
    let _ = w(0x2c, 1 << 24);
    let _ = until(0x2c, 1 << 24, 0);
    let _ = sdio::power(false);
    match result {
        Ok(()) => exit(0),
        Err(e) => {
            log(b"cyw43455: failed ", e as u32);
            exit(e)
        }
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(224)
}

static PEER: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
