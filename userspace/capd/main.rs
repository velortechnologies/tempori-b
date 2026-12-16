#![no_std]
#![no_main]
use tempori::{caps::*, exit};
// First policy: one authenticated client (1), one destination (2).
// Requests cannot select the owner, target or rights.
#[unsafe(no_mangle)]
unsafe extern "C" fn _start(args: *const u8) -> ! {
    if let Ok(me) = tempori::process::pid() {
        use tempori::{bird, process::wait_signal};
        if me == 0
            || bird::info(0) != Err(8)
            || bird::entry(0) != Err(8)
            || bird::authorize_issuer(me) != Err(8)
        {
            exit(21)
        }
        let mut out = [0; 64];
        if bird::read(b"/bird/proc/self/status", &mut out).is_err() {
            exit(22)
        }
        // A supervisor selects exactly one destination at spawn. Bit 1
        // requests a send-only grant to it; bit 2 terminates the issuer.
        let target = unsafe { args.cast::<u64>().read_unaligned() };
        let mut tx = None;
        loop {
            let bits = wait_signal(3, u64::MAX).unwrap();
            if bits & 2 != 0 {
                exit(0)
            }
            let grant = |owner, dst| {
                let limit = tempori::process::now() + 500_000_000;
                loop {
                    match issue(owner, dst, false) {
                        Ok(h) => break h,
                        Err(2) if tempori::process::now() < limit => {}
                        _ => exit(24),
                    }
                }
            };
            let channel = *tx.get_or_insert_with(|| grant(me, 0));
            let h = grant(0, target);
            let limit = tempori::process::now() + 500_000_000;
            loop {
                match send(channel, h) {
                    Ok(()) => break,
                    Err(2) if tempori::process::now() < limit => {}
                    _ => exit(25),
                }
            }
        }
    }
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
