#![no_std]
#![no_main]
use tempori::{exit, process::*, write};
fn child(arg: u64) -> Pid {
    spawn(b"/sbin/aschild", arg).unwrap()
}
fn join(p: Pid, expected: u64) {
    if wait(p, now() + 2_000_000_000) != Ok(expected) {
        exit(18)
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn _start() -> ! {
    let big = spawn_with_stack(b"/sbin/aschild", 9, 64).unwrap();
    match wait(big, now() + 2_000_000_000) {
        Ok(LOAD_FAILED) => {
            join(child(8), 0);
            write(b"AS: OOM rollback + recovery OK\n");
            exit(0)
        }
        Ok(0) => {}
        _ => exit(16),
    }
    for _ in 0..8 {
        let a = child(1);
        let b = spawn_with_signal(b"/sbin/aschild", a << 8 | 2, a).unwrap();
        join(a, 1);
        join(b, 2);
    }
    if spawn_with_stack(b"/sbin/aschild", 9, 65) != Err(3) {
        exit(15)
    }
    join(spawn_with_stack(b"/sbin/aschild", 9, 8).unwrap(), 0);
    join(spawn_with_stack(b"/sbin/aschild", 10, 8).unwrap(), FAULT);
    for case in 3..=7 {
        join(child(case), FAULT)
    }
    join(child(8), 0);
    write(b"AS: private images + fault recovery OK\n");
    exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(19)
}
