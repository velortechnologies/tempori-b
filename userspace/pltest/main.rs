#![no_std]
#![no_main]
use tempori::{exit, process::*};
#[unsafe(no_mangle)]
unsafe extern "C" fn _start(args: *const u64) -> ! {
    let me = pid().unwrap();
    if me == 0
        || kill(me) != Err(8)
        || signal(me, 1) != Err(8)
        || tempori::caps::issue(0, 1, true) != Err(8)
    {
        exit(101)
    }
    let p = tempori::heap::allocate(8192, 4096);
    if p.is_null() {
        exit(102)
    }
    unsafe { p.write_volatile(1) }
    let arg = unsafe { args.read_unaligned() };
    match arg & 255 {
        1 => {
            if wait_signal(2, now() + 1_000_000_000) == Ok(2)
                && poll_signal(128) == Ok(128)
                && poll_signal(2) == Err(6)
            {
                exit(42)
            }
        }
        2 => unsafe { core::arch::asm!("brk #1", options(noreturn)) },
        3 => loop {
            core::hint::spin_loop()
        },
        4 => {
            if wait_signal(!0, u64::MAX) == Ok(64) {
                exit(66)
            }
        }
        7 | 8 => {
            if wait_signal(1, u64::MAX) != Ok(1) {
                exit(104)
            }
            // First generation leaves an unread message; successor must see none.
            if arg == 7 || tempori::caps::try_recv(0) == Err(1) {
                exit(0)
            }
        }
        6 => {
            let target = arg >> 8;
            if kill(target) == Err(8)
                && signal(target, 64) == Ok(())
                && wait_signal(1, u64::MAX) == Ok(1)
                && signal(target, 64) == Err(3)
            {
                exit(77)
            }
        }
        5 => {
            if poll_signal(!0) == Err(6) && wait_signal(1, now() + 100_000) == Err(6) {
                exit(0)
            }
        }
        _ => {}
    }
    exit(103)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(91)
}
