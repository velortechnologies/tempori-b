#![no_std]
#![no_main]
mod entry;
use tempori::{bootctl::request, write};

fn run(args: &[u8]) {
    let code = match args {
        b"" => 94,
        b"stop" => 95,
        _ => { write(b"usage: encoder [stop]\r\n"); return; }
    };
    write(if request(code) == 0 { b"ok\r\n" } else { b"encoder: unavailable\r\n" });
}
