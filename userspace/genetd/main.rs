#![no_std]
#![no_main]
use tempori::{
    dynamic::*,
    exit,
    header::genet::{self, read as r, write as w},
    link::{HEAD, Link, MAX},
    process::{now, poll_signal},
    shm::{Access::ReadWrite, create},
    write,
};
const MAC: [u8; 6] = [2, 0x54, 0x42, 4, 0, 15];
fn delay(us: u64) {
    sleep_until(now() + us * 1000)
}
fn mdio(reg: u64) -> Result<u64, u64> {
    w(0xe14, reg << 16)?;
    let end = now() + 5_000_000;
    loop {
        let v = r(0xe14)?;
        if v & 0x20000000 == 0 {
            return if v & 0x10000000 == 0 {
                Ok(v & 65535)
            } else {
                Err(10)
            };
        }
        if now() > end {
            return Err(6);
        }
    }
}
fn up() -> Result<(), u64> {
    for (o, v) in [
        (8, 2),
        (8, 0),
        (0x808, 0),
        (0x808, 0xa000),
        (0x808, 0),
        (0xd80, 7),
        (0xd80, 0),
    ] {
        w(o, v)?;
        delay(20)
    }
    w(0x814, 1536)?;
    w(0x300, r(0x300)? | 2)?;
    w(0x3b4, 1)?;
    w(4, 3)?;
    w(
        0x80c,
        u32::from_be_bytes(MAC[..4].try_into().unwrap()) as u64,
    )?;
    w(0x810, u16::from_be_bytes([MAC[4], MAC[5]]) as u64)?;
    if matches!(mdio(2)?, 0 | 65535) {
        return Err(10);
    }
    let end = now() + 8_000_000_000;
    while mdio(1)? & 0x24 != 0x24 {
        if now() > end {
            return Err(6);
        }
        delay(50000)
    }
    let common = mdio(4)? & mdio(5)?;
    let speed = if mdio(9)? & 0x200 != 0 && mdio(10)? & 0x800 != 0 {
        write(b"genetd: PHY 1000 full\n");
        2
    } else if common & 0x100 != 0 {
        write(b"genetd: PHY 100 full\n");
        1
    } else if common & 0x40 != 0 {
        0
    } else {
        return Err(10);
    };
    w(0x8c, (r(0x8c)? & !0x20) | 0x10050)?;
    w(0x808, speed << 2)?;
    genet::setup()?;
    w(0x808, (speed << 2) | 3)?;
    Ok(())
}
fn tx(peer: u64, link: &Link) -> Result<(), u64> {
    if recv(peer, now() + 1_000_000_000)? != 1 {
        return Err(3);
    }
    let (id, n) = link.pop(true)?;
    if n == 0 {
        return Ok(());
    }
    let frame = unsafe { core::slice::from_raw_parts_mut(link.slot(true, id).add(HEAD), MAX) };
    let size = n.max(60);
    frame[n..size].fill(0);
    let mut private = [0; MAX];
    private[..n].copy_from_slice(&frame[..n]);
    let end = now() + 100_000_000;
    loop {
        match genet::send(&private[..size]) {
            Ok(_) => return Ok(()),
            Err(2) => (),
            Err(e) => return Err(e),
        }
        if now() >= end {
            return Err(6);
        }
        w(0x208, 0x12000)?;
        genet::arm()?;
        match genet::send(&private[..size]) {
            Ok(_) => return Ok(()),
            Err(2) => (),
            Err(e) => return Err(e),
        }
        match wait_any([None, None], 0, Interrupt::Genet, end) {
            Ok(_) | Err(6) => (),
            Err(e) => return Err(e),
        }
    }
}
fn run(peer: u64) -> Result<(), u64> {
    let pool = create(9)?;
    let base = pool.map(ReadWrite)?;
    let link = unsafe { Link::new(base) };
    unsafe { core::ptr::copy_nonoverlapping(MAC.as_ptr(), base.add(1024), 6) }
    up()?;
    write(b"genetd: DMA ready\n");
    pool.send_to(peer, ReadWrite)?;
    write(b"genetd: SHM granted\n");
    tx(peer, &link)?;
    write(b"genetd: IRQ189 online\n");
    let mut frame = [0u8; MAX];
    let mut id = 0;
    let mut first = true;
    let mut irq_seen = false;
    loop {
        if poll_signal(2).is_ok() {
            send(peer, 3)?;
            tx(peer, &link)?
        }
        w(0x208, 0x12000)?;
        genet::arm()?;
        let n = genet::receive(&mut frame)?;
        if n == 0 {
            let bits = wait_any([None, None], 2, Interrupt::Genet, u64::MAX)?;
            if !irq_seen && bits & INTERRUPT != 0 {
                write(b"genetd: first IRQ wake\n");
                irq_seen = true;
            }
            continue;
        }
        if n < 14 || frame[..6] != MAC {
            continue;
        }
        unsafe { core::ptr::copy_nonoverlapping(frame.as_ptr(), link.slot(false, id).add(HEAD), n) }
        if first {
            write(b"genetd: first RX\n");
            first = false;
        }
        link.push(false, id, n)?;
        send(peer, 1)?;
        tx(peer, &link)?;
        id = (id + 1) % 8;
    }
}
mod ec;
fn hex(n: u16) {
    let mut b = *b"0000";
    for i in 0..4 {
        b[3 - i] = b"0123456789abcdef"[((n >> (4 * i)) & 15) as usize]
    }
    write(&b)
}
fn probe() -> Result<(), u64> {
    up()?;
    let mut b = [0; MAX];
    let mut good = 0;
    for i in 1..=8 {
        genet::send(&ec::request(MAC, i))?;
        let end = now() + 80_000_000;
        while now() < end {
            let n = genet::receive(&mut b)?;
            if let Some((wc, al)) = ec::parse(&b[..n], i) {
                write(b"ec: WKC=");
                hex(wc);
                write(b" AL=");
                hex(al);
                write(b"\n");
                good += 1;
                break;
            }
        }
        delay(5000);
    }
    if good != 8 {
        return Err(6);
    }
    write(b"ec: 8/8 read only OK\n");
    Ok(())
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(args: *const u64) -> ! {
    if unsafe { args.read_unaligned() } == 0x88a4 {
        if let Err(e) = probe() {
            write(b"ec: failed ");
            hex(e as u16);
            write(b"\n");
            exit(e)
        }
        exit(0)
    }
    let e = run(unsafe { args.add(1).read_unaligned() })
        .err()
        .unwrap_or(0);
    write(match e {
        3 => b"genetd: buffer or argument error\n",
        2 => b"genetd: busy\n",
        6 => b"genetd: timeout\n",
        10 => b"genetd: PHY error\n",
        8 => b"genetd: denied\n",
        _ => b"genetd: stopped\n",
    });
    exit(e)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    write(b"genetd: panic\n");
    exit(222)
}
