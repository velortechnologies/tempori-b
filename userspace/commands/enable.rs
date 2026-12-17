#![no_std]
#![no_main]
mod entry;
use tempori::{bootctl::request, write};
mod service;

fn run(args: &[u8]) {
    let Some(k) = service::group(args) else {
        write(b"service: unknown\r\n");
        return;
    };
    write(if request(2 + k) == 0 { b"ok\r\n" } else { b"service: failed\r\n" });
}
