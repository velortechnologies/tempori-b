#![no_std]
#![no_main]
use tempori::{dynamic::send, exit, process::wait_signal};
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    send(0, 1).unwrap();
    #[cfg(fault_once)]
    if tempori::process::pid().unwrap() < 32 {
        tempori::dynamic::sleep_until(tempori::process::now() + 200_000_000);
        unsafe { core::arch::asm!("brk #11", options(noreturn)) }
    }
    let _ = wait_signal(1, u64::MAX);
    exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(164)
}
