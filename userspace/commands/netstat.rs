#![no_std]
#![no_main]
mod entry;
use tempori::{bootctl::request, write};
fn run(args: &[u8]) {
    if !args.is_empty() {
        write(b"usage: netstat\r\n");
        return;
    }
    if request(125) != 0 {
        write(b"network unavailable\r\n");
        return;
    }
    write(b"Proto Local Foreign State PID\r\n");
    for _ in 0..4096 {
        let v = request(126);
        if v == 0 {
            return;
        }
        if v < 0 {
            break;
        }
        let data = v.to_le_bytes();
        let n = data.iter().position(|&b| b == 0).unwrap_or(7);
        if data[..n].iter().any(|b| !matches!(b, 10 | 13 | 32..=126)) {
            break;
        }
        write(&data[..n])
    }
    write(b"netstat: incomplete\r\n");
}
