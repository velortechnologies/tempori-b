#![no_std]
#![no_main]
mod entry;
use tempori::{bootctl::request, write};
mod service;

fn run(args: &[u8]) {
    if cfg!(pi_lab) && args == b"net" {
        write(if request(43) == 0 { b"starting\r\n" } else { b"net: failed\r\n" });
        return;
    }
    if cfg!(pi_lab) && let Some(i) = service::index(args, b"ethercatd -i ") {
        write(if request(70 + i) == 0 { b"ok\r\n" } else { b"ethercat: unavailable\r\n" });
        return;
    }
    if let Some(i) = service::index(args, b"i2cd -i ") {
        write(if request(50 + i) == 0 { b"ok\r\n" } else { b"service: failed\r\n" });
        return;
    }
    let Some(k) = service::group(args) else {
        write(b"service: unknown\r\n");
        return;
    };
    write(if request(4 + k) == 0 { b"ok\r\n" } else { b"service: failed\r\n" });
}
