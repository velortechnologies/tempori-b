#![no_std]
#![no_main]
#[path = "../tempori.rs"]
mod tempori;
use tempori::{exit, write};

fn cat(path: &[u8]) -> Result<(), &'static [u8]> {
    let mut buf = [0; 256];
    let mut offset = 0;
    loop {
        match tempori::read_at(path, offset, &mut buf) {
            0 => return Ok(()),
            -2 => return Err(b"no such file"),
            -20 => return Err(b"not a directory"),
            -21 => return Err(b"is a directory"),
            n if n > 0 => {
                write(&buf[..n as usize]);
                offset += n as u64;
            }
            _ => return Err(b"read error"),
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn _start(start: &tempori::Start) -> ! {
    let mut paths = tempori::strings(&start.args).skip(1).peekable();
    if paths.peek().is_none() {
        write(b"usage: cat FILE...\r\n");
        exit(2);
    }
    let mut status = 0;
    for path in paths {
        if let Err(msg) = cat(path) {
            write(b"cat: ");
            write(path);
            write(b": ");
            write(msg);
            write(b"\r\n");
            status = 1;
        }
    }
    exit(status)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(3)
}
