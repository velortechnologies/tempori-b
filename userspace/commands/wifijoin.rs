#![no_std]
#![no_main]
mod entry;
use tempori::{bootctl::request, write};

fn run(args: &[u8]) {
    if !args.is_empty() { write(b"usage: wifijoin\r\n"); return; }
    if request(46) != 0 {
        return;
    }
    write(b"PMK ready\n");
    let mut ok = true;
    let mut n = 0;
    loop {
        let b = tempori::read_byte();
        if b == 10 || b == 13 {
            break;
        }
        if n >= 64 || !b.is_ascii_hexdigit() {
            ok = false;
            continue;
        }
        let x = if b <= b'9' {
            b - b'0'
        } else {
            b.to_ascii_lowercase() - b'a' + 10
        };
        if request(128 + x as u64) != 0 {
            ok = false
        }
        n += 1;
    }
    let code = request(if ok && n == 64 { 47 } else { 48 });
    if !ok || n != 64 || code != 0 {
        write(b"wifi: input rejected\n")
    }
}
