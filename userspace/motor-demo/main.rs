#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]
use core::fmt::{Arguments, Write};
use tempori_tgz::{CSP, ID, cia402::*, motion::*};
struct Console;
impl Write for Console {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        #[cfg(target_os = "none")]
        tempori::write(s.as_bytes());
        #[cfg(not(target_os = "none"))]
        print!("{}", s);
        Ok(())
    }
}
fn log(a: Arguments) {
    let _ = Console.write_fmt(a);
}
fn number(a: Option<&[u8]>) -> Option<i32> {
    core::str::from_utf8(a?).ok()?.parse().ok()
}
fn run<'a>(mut args: impl Iterator<Item = &'a [u8]>) -> bool {
    let mode = args.next();
    if mode == Some(&b"status"[..]) {
        let Some(sw) = args
            .next()
            .and_then(|b| core::str::from_utf8(b).ok())
            .and_then(|s| u16::from_str_radix(s.trim_start_matches("0x"), 16).ok())
        else {
            return false;
        };
        if args.next().is_some() {
            return false;
        }
        log(format_args!("decoded 0x{sw:04x} {:?}\n", decode(sw)));
        return true;
    }
    if mode != Some(&b"sim"[..]) {
        return false;
    }
    let (Some(mut pos), Some(goal)) = (number(args.next()), number(args.next())) else {
        return false;
    };
    if args.next().is_some() || pos.abs_diff(goal) > 4096 {
        return false;
    }
    let l = Limits {
        period_ns: 500000,
        step: 8,
        travel: 4096,
        tracking: 32,
        transitions: 10,
    };
    let Ok(mut a) = Axis::new(ID, CSP, [40; 2], l) else {
        return false;
    };
    let mut sw = 0x40u16;
    let mut stop = false;
    let mut previous = Phase::Cold;
    for seq in 1..=528 {
        let mut b = [0; 40];
        b[..4].copy_from_slice(&pos.to_le_bytes());
        b[12..14].copy_from_slice(&sw.to_le_bytes());
        let stamp = seq * l.period_ns;
        let sample = Sample {
            seq,
            stamp,
            now: stamp,
            wkc: [3, 0],
            input: &b,
        };
        let Ok(out) = a.update(sample, goal, stop) else {
            return false;
        };
        let phase = a.phase();
        if phase != previous {
            log(format_args!("SIM seq={seq} pos={pos} {phase:?}\n"));
            previous = phase;
        }
        if phase == Phase::Stopped {
            return pos == goal;
        }
        if phase == Phase::Running && pos == goal {
            stop = true
        }
        sw = match out[12] {
            6 => 33,
            7 => 35,
            15 => 39,
            0 => 64,
            _ => return false,
        };
        pos = i32::from_le_bytes([out[0], out[1], out[2], out[3]]);
    }
    false
}
fn finish(ok: bool) -> i32 {
    if ok {
        0
    } else {
        log(format_args!(
            "usage: motor-demo status HEX | sim START GOAL (offline, max delta 4096)\n"
        ));
        2
    }
}
#[cfg(not(target_os = "none"))]
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    std::process::exit(finish(run(args.iter().map(|s| s.as_bytes()))))
}
#[cfg(target_os = "none")]
#[unsafe(no_mangle)]
pub extern "C" fn _start(s: &tempori::Start) -> ! {
    let args = tempori::strings(&s.args).skip(1);
    #[cfg(pi_lab)]
    {
        let mut a = tempori::strings(&s.args).skip(1);
        let code = match (a.next(), a.next(), a.next()) {
            (Some(b"set-csp"), None, None) => Some(96),
            (Some(b"check-csp"), None, None) => Some(97),
            (Some(b"stroke"), Some(b"confirm-local"), None) => Some(98),
            _ => None,
        };
        if let Some(code) = code {
            if tempori::bootctl::request(code) != 0 {
                tempori::write(b"motor-demo: session failed\r\n");
                tempori::exit(1)
            }
            tempori::exit(0)
        }
    }
    tempori::exit(finish(run(args)) as _)
}
#[cfg(target_os = "none")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    tempori::exit(2)
}
