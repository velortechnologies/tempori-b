#![no_std]
#![no_main]

#[path = "../tempori.rs"]
mod tempori;
use tempori::{exit, write};

fn ls(path: &[u8]) {
    let mut name = [0u8; 256];
    for index in 0..64 {
        let result = tempori::read_dir(path, index, &mut name);
        match result {
            0 => break,
            -20 => {
                write(b"ls: not a directory\r\n");
                exit(1);
            }
            -2 => {
                write(b"ls: no such directory\r\n");
                exit(1);
            }
            n if n < 0 => {
                write(b"ls: read error\r\n");
                exit(1);
            }
            _ => {}
        }
        let bytes = &mut name[..(result as usize & 0xffff)];
        for b in bytes.iter_mut() {
            if !b.is_ascii_graphic() {
                *b = b'?';
            }
        }
        write(bytes);
        if result & 0x10000 != 0 {
            write(b"/");
        }
        write(b"\r\n");
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn _start(start: &tempori::Start) -> ! {
    let mut args = tempori::strings(&start.args).skip(1);
    let path = args.next().unwrap_or(b"/");
    if args.next().is_some() || !path.starts_with(b"/") {
        write(b"usage: ls [/path]\r\n");
        exit(2);
    }
    ls(path);
    exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(3)
}
