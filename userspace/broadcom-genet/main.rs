#![no_std]
#![no_main]
use tempori::{
    dynamic::*,
    exit,
    header::genet::{self, write as w},
    link::{HEAD, Link, MAX},
    process::{now, poll_signal},
    shm::{Access::ReadWrite, create},
    write,
};
mod phy;
use phy::{MAC, up};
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
    write(b"broadcom-genet: DMA ready\n");
    pool.send_to(peer, ReadWrite)?;
    write(b"broadcom-genet: SHM granted\n");
    tx(peer, &link)?;
    write(b"broadcom-genet: IRQ189 online\n");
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
                write(b"broadcom-genet: first IRQ wake\n");
                irq_seen = true;
            }
            continue;
        }
        if n < 14 || frame[..6] != MAC {
            continue;
        }
        unsafe { core::ptr::copy_nonoverlapping(frame.as_ptr(), link.slot(false, id).add(HEAD), n) }
        if first {
            write(b"broadcom-genet: first RX\n");
            first = false;
        }
        link.push(false, id, n)?;
        send(peer, 1)?;
        tx(peer, &link)?;
        id = (id + 1) % 8;
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(args: *const u64) -> ! {
    let e = run(unsafe { args.add(1).read_unaligned() })
        .err()
        .unwrap_or(0);
    write(match e {
        3 => b"broadcom-genet: buffer or argument error\n",
        2 => b"broadcom-genet: busy\n",
        6 => b"broadcom-genet: timeout\n",
        10 => b"broadcom-genet: PHY error\n",
        8 => b"broadcom-genet: denied\n",
        _ => b"broadcom-genet: stopped\n",
    });
    exit(e)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    write(b"broadcom-genet: panic\n");
    exit(222)
}
