#![no_std]
#![no_main]
mod entry;
use tempori::{bootctl::request, write};
mod service;

fn run(args: &[u8]) {
    if let Some(i) = service::index(args, b"i2cd -i ") {
        write(if request(60 + i) == 0 { b"ok\r\n" } else { b"service: failed\r\n" });
        return;
    }
    let Some(k) = service::group(args) else {
        write(b"service: unknown\r\n");
        return;
    };
    write(if request(6 + k) == 0 { b"ok\r\n" } else { b"service: failed\r\n" });
}
