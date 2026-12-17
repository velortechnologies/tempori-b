#![no_std]
#![no_main]
mod entry;
use tempori::{bootctl::request, write};

fn run(args: &[u8]) {
    if !args.is_empty() { write(b"usage: ps\r\n"); return; }
    let mut d = [0u8; 20];
    for (i, name) in [
        b"init" as &[u8],
        b"procd",
        b"netd",
        b"virtio-netd",
        b"udpd",
        b"beacon",
    ]
    .iter()
    .enumerate()
    {
        let mut pid = request(16 + i as u64);
        if pid == -1 {
            continue;
        }
        if pid < 0 {
            write(b"ps: unavailable\r\n");
            return;
        }
        let mut n = 20;
        loop {
            n -= 1;
            d[n] = b'0' + (pid % 10) as u8;
            pid /= 10;
            if pid == 0 {
                break;
            }
        }
        write(&d[n..]);
        write(b" ");
        write(name);
        write(b"\r\n");
    }
    write(b"boot:1 bsh\r\nboot:2 vfsd\r\n");
}
