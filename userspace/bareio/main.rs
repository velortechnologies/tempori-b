#![no_std]
#![no_main]
use tempori_bare_sdk::Bare;
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(args: *const u64) -> ! {
    let mut b = unsafe { Bare::from_start(args) };
    b.announce("motor-control", 1).unwrap();
    loop {
        b.heartbeat();
        #[cfg(not(ignore_stop))]
        if b.stop_requested() {
            tempori_bare_sdk::exit(0)
        }
        if let Some(v) = b.try_recv(0) {
            b.publish([v; 8]);
            let _ = b.try_send(1, v ^ b.mailbox());
        }
        core::hint::spin_loop();
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    tempori_bare_sdk::exit(1)
}
