#![no_std]
#![no_main]
use tempori::{exit, process::*};
fn check(ok: bool, n: u64) {
    if !ok {
        exit(n)
    }
}
fn start(arg: u64) -> Pid {
    spawn(b"/sbin/pltest", arg).unwrap_or_else(|_| exit(20))
}
fn join(p: Pid) -> u64 {
    wait(p, now() + 2_000_000_000).unwrap_or_else(|e| exit(1000 + p * 10 + e))
}
#[unsafe(no_mangle)]
unsafe extern "C" fn _start(args: *const u8) -> ! {
    let block = unsafe { core::slice::from_raw_parts(args, 256) };
    if block[2] != 14 {
        // Normal profile: supervise the first approved image; bound restart attempts.
        let path = block.split(|b| *b == 0).next().unwrap();
        for _ in 0..4 {
            let p = spawn(path, 0).unwrap_or_else(|_| exit(11));
            match wait(p, u64::MAX) {
                Ok(0) => exit(0),
                Ok(_) => {}
                Err(_) => exit(12),
            }
        }
        exit(13)
    }
    check(spawn(b"/bad", 0) == Err(3), 22);
    for _ in 0..16 {
        let a = start(1);
        let b = start(2);
        check(a != b && spawn(b"/sbin/pltest", 0) == Err(2), 23);
        check(signal(a, 0x82).is_ok(), 24);
        check(join(a) == 42, 25);
        check(join(b) == FAULT, 26);
        let p = start(3);
        check(
            p != a && kill(a) == Err(3) && signal(a, 1) == Err(3) && wait(a, 0) == Err(3),
            27,
        );
        check(wait(p, now() + 3_000_000) == Err(6), 28);
        check(kill(p).is_ok() && join(p) == KILLED, 29);
        let q = start(4);
        check(wait(q, now() + 1_000_000) == Err(6), 30);
        check(kill(q).is_ok() && join(q) == KILLED, 31);
        check(join(start(5)) == 0, 32);
        let target = start(4);
        let holder = spawn_with_signal(b"/sbin/pltest", target << 8 | 6, target).unwrap();
        check(join(target) == 66, 33);
        let next = start(4);
        check(signal(holder, 1).is_ok() && join(holder) == 77, 34);
        check(kill(next).is_ok() && join(next) == KILLED, 35);
    }
    tempori::write(b"procd: 128 reaped\n");
    exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(90)
}
