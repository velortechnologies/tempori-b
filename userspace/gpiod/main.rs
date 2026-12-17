#![no_std]
#![no_main]
use tempori::{devfs, dynamic::*, exit, header::controller::*, process::now};
fn handle(r: u64) -> Result<u64, u64> {
    let p = (r >> 8) & 255;
    let op = r & 255;
    if op == 4 && p == 27 {
        let res = wait_any([None, None], 0, Interrupt::Gpio, now() + 20_000_000)
            .and_then(|_| gpio(27, 4, 0));
        gpio(27, 3, 0)?;
        return res;
    }
    gpio(p, op, r >> 16)
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(args: *const u64) -> ! {
    assert_eq!(bsc_init(), Err(8));
    if unsafe { args.read_unaligned() } == 0 {
        serve(handle)
    }
    gpio(27, 3, 0).unwrap();
    send(0, devfs::REGISTER | 16).unwrap();
    loop {
        let p = recv(0, u64::MAX).unwrap();
        while let Ok(req) = recv(p, u64::MAX) {
            if send(p, handle(req).unwrap_or_else(|e| e.clamp(1, 255) << 56)).is_err() {
                break;
            }
        }
        gpio(27, 3, 0).unwrap();
        gpio(17, 1, 2).unwrap();
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(211)
}
