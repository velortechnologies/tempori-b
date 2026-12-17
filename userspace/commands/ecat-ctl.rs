#![no_std]
#![no_main]
mod entry;
use tempori::{bootctl::request, write};
#[path = "../ec_cli.rs"]
mod ec_cli;

fn run(args: &[u8]) {
    let Some(packet) = ec_cli::parse(args) else {
        write(ec_cli::HELP);
        return;
    };
    if request(90) != 0 {
        return;
    }
    for v in packet {
        for n in [v >> 4, v & 15] {
            if request(160 + n as u64) != 0 {
                write(b"ecat-ctl: control failed\n");
                return;
            }
        }
    }
    if request(91) != 0 {
        write(b"ecat-ctl: failed\n")
    }
}
