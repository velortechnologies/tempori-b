#![no_std]
#![no_main]
mod entry;
use tempori::{bootctl::request, write};

fn run(args: &[u8]) {
    if !args.is_empty() {
        write(b"usage: wifiprobe\r\n");
    } else if request(44) != 0 {
        write(b"wifi: probe failed\r\n");
    }
}
