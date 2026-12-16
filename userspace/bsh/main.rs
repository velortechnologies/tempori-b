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
                return;
            }
            -2 => {
                write(b"ls: no such directory\r\n");
                return;
            }
            n if n < 0 => {
                write(b"ls: read error\r\n");
                return;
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
fn execute(line: &[u8]) {
    let mut args = line
        .split(|b| b.is_ascii_whitespace())
        .filter(|s| !s.is_empty());
    let Some(cmd) = args.next() else { return };
    if cmd != b"ls" {
        write(b"bsh: unknown command\r\n");
        return;
    }
    let path = args.next().unwrap_or(b"/");
    if args.next().is_some() || !path.starts_with(b"/") {
        write(b"usage: ls [/path]\r\n");
        return;
    }
    ls(path);
}
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    write(b"Bird Shell\r\n");
    let mut line = [0u8; 256];
    let mut cr = false;
    loop {
        write(b"bsh> ");
        let mut len = 0;
        loop {
            let b = tempori::read_byte();
            if cr && b == b'\n' {
                cr = false;
                continue;
            }
            cr = false;
            match b {
                b'\r' | b'\n' => {
                    cr = b == b'\r';
                    write(b"\r\n");
                    execute(&line[..len]);
                    break;
                }
                4 if len == 0 => {
                    write(b"\r\n");
                    exit(0);
                }
                3 => {
                    write(b"^C\r\n");
                    break;
                }
                8 | 127 if len > 0 => {
                    len -= 1;
                    write(b"\x08 \x08");
                }
                32..=126 if len < line.len() => {
                    line[len] = b;
                    write(&line[len..len + 1]);
                    len += 1;
                }
                32..=126 => write(b"\x07"),
                _ => {}
            }
        }
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(3)
}
