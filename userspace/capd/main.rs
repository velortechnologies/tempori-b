#![no_std]
#![no_main]
use tempori::{caps::*, exit};
// First policy: one authenticated client (1), one destination (2).
// Requests cannot select the owner, target or rights.
#[unsafe(no_mangle)]
unsafe extern "C" fn _start(args: *const u8) -> ! {
    let demo = unsafe { *args.add(2) } == 13;
    if task_id() != 0 {
        exit(11)
    }
    let mut live = None;
    loop {
        let Ok(req) = control_recv(1) else { exit(12) };
        let reply = match req {
            1 if live.is_none() => {
                live = issue(1, 2, true).ok();
                live.unwrap_or(0)
            }
            2 if live.is_some() => {
                if revoke(live.unwrap()).is_err() {
                    exit(13)
                }
                live = None;
                1
            }
            3 if demo => exit(0),
            _ => 0,
        };
        if control_send(1, reply).is_err() {
            exit(14)
        }
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(15)
}
