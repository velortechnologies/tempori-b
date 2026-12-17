#![no_std]
#![no_main]
use tempori::{
    dynamic::*,
    exit,
    link::{HEAD, Link, MAX},
    shm::{Access::ReadWrite, create},
    virtio::{N, Queue, Transport},
    write,
};
fn ack(t: &Transport) {
    let cause = t.read(0x60).unwrap() & 3;
    if cause != 0 {
        t.write(0x64, cause).unwrap()
    }
}
fn next(t: &Transport, q: &mut Queue) -> (usize, usize) {
    loop {
        ack(t);
        if let Some(done) = q.pop().unwrap() {
            return done;
        }
        t.wait(u64::MAX).unwrap();
    }
}
fn transmit(t: &Transport, tx: &mut Queue, link: &Link, expected: usize) {
    let (id, n) = link.pop(true).unwrap();
    assert_eq!(id, expected);
    if n == 0 {
        return;
    }
    unsafe { link.slot(true, id).write_bytes(0, HEAD) }
    tx.put(id, n + HEAD).unwrap();
    tx.kick().unwrap();
    assert_eq!(next(t, tx).0, id);
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(args: *const u64) -> ! {
    let mode = unsafe { args.read_unaligned() };
    let peer = unsafe { args.add(1).read_unaligned() };
    let pool = create(9).unwrap();
    let rings = create(2).unwrap();
    let base = pool.map(ReadWrite).unwrap();
    let ring = rings.map(ReadWrite).unwrap();
    let link = unsafe { Link::new(base) };
    assert!(Transport::bind(rings, pool).err() == Some(8));
    let t = Transport::bind(pool, rings).unwrap_or_else(|_| exit(145));
    assert_eq!(pool.close(), Err(2));
    assert_eq!(rings.unmap(), Err(2));
    assert_eq!(t.write(0x80, 0), Err(8));
    assert_eq!(t.write(0x20, 1 << 28), Err(8));
    assert_eq!(t.read(8), Ok(1));
    t.write(0x70, 1).unwrap();
    t.write(0x70, 3).unwrap();
    for (select, required) in [(0, 32), (1, 1)] {
        t.write(0x14, select).unwrap();
        if t.read(0x10).unwrap() & required == 0 {
            exit(146)
        }
        t.write(0x20, required).unwrap()
    }
    t.write(0x70, 11).unwrap();
    assert_eq!(t.read(0x70), Ok(11));
    let a = t.read(0x100).unwrap().to_le_bytes();
    let b = t.read(0x104).unwrap().to_le_bytes();
    unsafe {
        core::ptr::copy_nonoverlapping(a.as_ptr(), base.add(1024), 4);
        core::ptr::copy_nonoverlapping(b.as_ptr(), base.add(1028), 2)
    }
    let mut rx = unsafe { t.queue(0, ring) }.unwrap();
    let mut tx = unsafe { t.queue(1, ring) }.unwrap();
    assert_eq!(tx.put(0, 2049), Err(3));
    for id in 0..N {
        rx.put(id, 2048).unwrap()
    }
    assert_eq!(rx.put(0, 2048), Err(3));
    t.write(0x70, 15).unwrap();
    rx.kick().unwrap();
    if mode == 2 {
        write(b"virtio-netd: armed RX crash probe\n");
        unsafe { core::arch::asm!("brk #9", options(noreturn)) }
    }
    assert!(rings.grant(peer, ReadWrite).err() == Some(8));
    assert_eq!(rings.send_to(peer, ReadWrite), Err(8));
    pool.send_to(peer, ReadWrite).unwrap();
    assert_eq!(recv(peer, u64::MAX), Ok(1));
    transmit(&t, &mut tx, &link, 0);
    if mode == 3 {
        send(0, 1).unwrap();
    } else {
        write(b"virtio-netd: link up, IRQ48\n");
    }
    loop {
        if tempori::process::poll_signal(2).is_ok() {
            send(peer, 3).unwrap();
            let status = recv(peer, u64::MAX).unwrap();
            transmit(&t, &mut tx, &link, 0);
            if status == 2 {
                break;
            }
        }
        ack(&t);
        let Some((id, n)) = rx.pop().unwrap() else {
            let bits = wait_any([None, None], 2, Interrupt::Virtio, u64::MAX).unwrap();
            if bits & INTERRUPT != 0 {
                t.wait(0).unwrap()
            }
            continue;
        };
        if (HEAD + 14..=HEAD + MAX).contains(&n) {
            link.push(false, id, n - HEAD).unwrap();
            send(peer, 1).unwrap();
            let status = recv(peer, u64::MAX).unwrap();
            transmit(&t, &mut tx, &link, id);
            if status == 2 {
                break;
            }
        }
        rx.put(id, 2048).unwrap();
        rx.kick().unwrap()
    }
    t.reset().unwrap();
    rings.close().unwrap();
    pool.close().unwrap();
    exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(144)
}
