#![no_std]
#![no_main]
mod entry;
use tempori::{bootctl::request, write};

fn run(args: &[u8]) {
    if !args.is_empty() {
        write(b"usage: gpiotest\r\n");
    } else if request(42) != 0 {
        write(b"gpio: unavailable\r\n");
    }
}
