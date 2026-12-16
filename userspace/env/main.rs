#![no_std]
#![no_main]

#[path = "../tempori.rs"]
mod tempori;
use tempori::{exit, write};

#[unsafe(no_mangle)]
pub extern "C" fn _start(start: &tempori::Start) -> ! {
    for item in tempori::strings(&start.env) {
        write(item);
        write(b"\r\n");
    }
    exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(3)
}
