#![no_std]
#![no_main]
// This client cannot supply a position, control word or device profile.
use tempori::{
    devfs,
    dynamic::{recv, send},
    ethercat::{BASE, BENCH_REPLY},
    exit,
    process::now,
    write,
};
fn hex(value: u32) {
    let mut b = *b"00000000\n";
    for i in 0..8 {
        b[7 - i] = b"0123456789abcdef"[((value >> (4 * i)) & 15) as usize]
    }
    write(&b)
}
fn run() -> Result<(), u64> {
    send(0, devfs::OPEN | BASE)?;
    let server = recv(0, now() + 500_000_000)?;
    if server == u64::MAX {
        return Err(3);
    }
    let end = now() + 3_500_000_000;
    let mut next = 0;
    loop {
        let msg = recv(server, end)?;
        if msg & BENCH_REPLY != 0 {
            let error = (msg & !BENCH_REPLY) >> 32;
            if error != 0 {
                return Err(error);
            }
            if next == 0 {
                return Err(30);
            }
            write(b"motor-demo: INIT confirmed, position=0x");
            hex(msg as u32);
            return Ok(());
        }
        if msg != next || now() >= end {
            return Err(30);
        }
        send(server, msg)?;
        next += 1;
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    match run() {
        Ok(()) => exit(0),
        Err(e) => {
            if e == 34 {
                write(b"motor-demo: axis 1 NotReady (0x6041)\n");
            }
            write(b"motor-demo: rejected or aborted, error=0x");
            hex(e as u32);
            exit(1)
        }
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(214)
}
