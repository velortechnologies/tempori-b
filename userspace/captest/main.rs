#![no_std]
#![no_main]
use tempori::{caps::*, exit};
fn check(ok: bool, code: u64) {
    if !ok {
        exit(code)
    }
}
fn request(w: u64) -> u64 {
    if control_send(0, w).is_err() {
        exit(31)
    }
    control_recv(0).unwrap_or_else(|_| exit(32))
}
fn next() -> u64 {
    loop {
        match try_recv(1) {
            Ok(w) => return w,
            Err(1) => {}
            _ => exit(33),
        }
    }
}
#[unsafe(no_mangle)]
extern "C" fn _start() -> ! {
    match task_id() {
        1 => {
            check(issue(1, 2, true) == Err(8), 41);
            check(control_send(2, 7) == Err(8), 42);
            check(request(99) == 0, 43);
            let h = request(1);
            check(h != 0 && request(1) == 0, 44);
            check(revoke(h) == Err(8) && send(h | 1 << 63, 7) == Err(8), 45);
            check(send(h, h).is_ok() && control_recv(2) == Ok(1), 46);
            check(
                copy_send(h, 2).is_ok() && send(h, 22).is_ok() && control_recv(2) == Ok(2),
                47,
            );
            check(request(2) == 1 && send(h, 9) == Err(8), 48);
            let new = request(1);
            check(new != 0 && new != h && send(h, 9) == Err(8), 49);
            check(send(new, 33).is_ok() && control_recv(2) == Ok(3), 50);
            check(control_send(0, 3).is_ok(), 51);
            check(control_recv(0) == Err(4) && send(new, 9) == Err(8), 58);
        }
        2 => {
            let h = next();
            check(send(h, 7) == Err(8) && control_send(1, 1).is_ok(), 52);
            check(next() == 22 && copy_send(h, 0) == Err(8), 53);
            check(
                send(h, 55).is_ok() && try_recv(2) == Ok(55) && control_send(1, 2).is_ok(),
                54,
            );
            check(
                next() == 33 && send(h, 7) == Err(8) && control_send(1, 3).is_ok(),
                55,
            );
        }
        _ => exit(56),
    }
    exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(57)
}
