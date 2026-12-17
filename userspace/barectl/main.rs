#![no_std]
#![no_main]
use tempori::{Start, bare::control, exit, strings, write};
fn usage() -> ! {
    write(b"barectl load CPU /path | start|stop|restart|status CPU\r\n");
    exit(2)
}
#[unsafe(no_mangle)]
pub extern "C" fn _start(start: &Start) -> ! {
    let mut args = strings(&start.args).skip(1);
    let op = match args.next() {
        Some(b"status") => 0,
        Some(b"load") => 1,
        Some(b"start") => 2,
        Some(b"stop") => 3,
        Some(b"restart") => 4,
        _ => usage(),
    };
    let Some([cpu @ b'1'..=b'7']) = args.next() else {
        usage()
    };
    let path = if op == 1 {
        args.next().unwrap_or_else(|| usage())
    } else {
        b""
    };
    if args.next().is_some() {
        usage()
    }
    let r = control((cpu - b'0') as u64, op, path);
    if r < 0 {
        write(match r {
            -1 => b"locked",
            -2 => b"no image",
            -8 => b"invalid ELF",
            -12 => b"no memory",
            -16 => b"busy",
            -110 => b"stop timeout",
            -22 => b"invalid CPU or path",
            -5 => b"fault",
            _ => b"denied",
        });
        write(b"\r\n");
        exit(1)
    }
    if op == 0 {
        write(match r & 255 {
            0 => b"parked",
            1 => b"running",
            2 => b"exited",
            3 => b"fault",
            4 => b"nonzero",
            6 => b"loaded",
            _ => b"failed",
        });
        if r & 256 != 0 {
            write(b" locked")
        }
        if r & 512 != 0 && r & 255 != 6 {
            write(b" staged")
        }
    } else {
        write(b"ok")
    }
    write(b"\r\n");
    exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(1)
}
