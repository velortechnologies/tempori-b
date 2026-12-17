#![no_std]
#![no_main]
mod entry;
use tempori::{bootctl::request, write};
mod service;

fn run(args: &[u8]) {
    if args.is_empty() {
        if request(45) != 0 { write(b"ec: probe unavailable\r\n"); }
    } else if let Some(i) = service::index(args, b"-i ") {
        write(if request(80 + i) == 0 { b"ok\r\n" } else { b"ethercat: unavailable\r\n" });
    } else {
        write(b"usage: ecprobe [-i N]\r\n");
    }
}
