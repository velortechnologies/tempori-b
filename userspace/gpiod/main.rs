#![no_std]
#![no_main]
use tempori::{exit, header::controller::*};
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    assert_eq!(bsc_init(), Err(8));
    serve(|r| gpio((r >> 8) & 255, r & 255, r >> 16))
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(211)
}
