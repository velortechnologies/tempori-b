#![no_std]
#![no_main]
mod entry;
use tempori::{vfs::readlink, write};
fn run(args: &[u8]) {
    let mut out = [0; 256];
    let n = readlink(args, &mut out);
    if n <= 0 {
        write(b"readlink: not a link\r\n");
        return;
    }
    write(&out[..n as usize]);
    write(b"\r\n");
}
