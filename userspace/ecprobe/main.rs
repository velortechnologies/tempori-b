#![no_std]
#![no_main]
use tempori::{devfs, ethercat::Ethercat, exit, write};
fn hex(n: u16) {
    let mut b = *b"0000";
    for i in 0..4 {
        b[3 - i] = b"0123456789abcdef"[((n >> (4 * i)) & 15) as usize]
    }
    write(&b)
}
fn run(arg: u64) -> Result<(), u64> {
    let mut path = *b"/dev/ethercat0";
    path[13] += devfs::parse(arg).ok_or(3u64)?;
    let mut ec = unsafe { Ethercat::open(core::str::from_utf8(&path).unwrap())? };
    for _ in 0..8 {
        let mut status = [0; 2];
        let wc = ec.exchange(7, 0x0130_0000, &mut status)?;
        write(b"ec: WKC=");
        hex(wc);
        write(b" AL=");
        hex(u16::from_le_bytes(status));
        write(b"\n");
        if wc == 0 {
            return Err(3);
        }
    }
    write(b"ec: 8/8 read only OK\n");
    Ok(())
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(args: *const u64) -> ! {
    exit(run(unsafe { args.read_unaligned() }).err().unwrap_or(0))
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(213)
}
