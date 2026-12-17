#![no_std]
#![no_main]
mod entry;
use tempori::{bootctl::request, write};

fn run(args: &[u8]) {
    if !args.is_empty() {
        write(b"usage: imu\r\n");
    } else if request(41) != 0 {
        write(b"imu: unavailable\r\n");
    }
}
