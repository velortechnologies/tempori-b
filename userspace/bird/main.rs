#![no_std]
#![no_main]
use tempori::{bird::*, caps::*, exit, process::*, write};
fn check(ok: bool, n: u64) {
    if !ok {
        exit(n)
    }
}
fn grant(d: Pid) -> u64 {
    signal(d, 1).unwrap();
    let limit = now() + 1_000_000_000;
    loop {
        match try_recv(d) {
            Ok(h) => return h,
            Err(1 | 2) if now() < limit => {}
            _ => exit(16),
        }
    }
}
fn join(p: Pid) {
    check(wait(p, now() + 1_000_000_000) == Ok(0), 11)
}
#[unsafe(no_mangle)]
unsafe extern "C" fn _start() -> ! {
    let mut buf = [0; 80];
    let n = read(b"/bird/proc/self/status", &mut buf).unwrap();
    write(&buf[..n]);
    check(
        read(b"/bird/proc/00/status", &mut buf) == Err(3)
            && read(b"/bird/proc/18446744073709551616/status", &mut buf) == Err(3),
        12,
    );
    let mut old = 0;
    let mut previous = 0;
    for round in 0..32 {
        let target = spawn(b"/sbin/pltest", 7).unwrap();
        let d = spawn(b"/sbin/capd", target).unwrap();
        check(
            entry(1) == Ok(d) && entry(0) == Ok(0) && info(d).unwrap() >> 8 == 2,
            13,
        );
        if round == 0 {
            let n = read(b"/bird/proc/5/status", &mut buf).unwrap();
            write(&buf[..n]);
        }
        authorize_issuer(d).unwrap();
        check(try_recv(d) == Err(1), 14);
        if old != 0 {
            check(send(old, 9) == Err(8), 15)
        }
        let h = grant(d);
        check(h != old, 17);
        if let Err(e) = send(h, 77) {
            exit(100 + e)
        }
        signal(target, 1).unwrap();
        join(target);
        let next = spawn(b"/sbin/pltest", 8).unwrap();
        check(
            next != target && send(h, 88) == Err(8) && try_recv(target) == Err(3),
            19,
        );
        signal(next, 1).unwrap();
        join(next);
        signal(d, 2).unwrap();
        join(d);
        check(
            info(d) == Err(3) && entry(1) == Err(3) && send(h, 8) == Err(8),
            18,
        );
        old = h;
    }
    // The destination stays live while the issuer exits.
    for _ in 0..2 {
        let d = spawn(b"/sbin/capd", 0).unwrap();
        authorize_issuer(d).unwrap();
        check(try_recv(d) == Err(1), 20);
        if previous != 0 {
            check(send(previous, 35) == Err(8), 23)
        }
        let h = grant(d);
        previous = h;
        check(send(h, 33).is_ok() && try_recv(0) == Ok(33), 21);
        signal(d, 2).unwrap();
        join(d);
        check(send(h, 34) == Err(8), 22);
    }
    write(b"bird: 32 generations OK\n");
    exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(90)
}
