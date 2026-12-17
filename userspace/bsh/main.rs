#![no_std]
#![no_main]

mod ip;
#[path = "../tempori.rs"]
mod tempori;
use tempori::{exit, write};

use tempori::{getenv, spawn_wait, strings};

fn append(block: &mut [u8; 256], used: &mut usize, s: &[u8]) -> bool {
    let end = *used + s.len();
    if end >= block.len() {
        return false;
    }
    block[*used..end].copy_from_slice(s);
    *used = end + 1;
    true
}

fn update(env: &mut [u8; 256], key: &[u8], assignment: Option<&[u8]>) {
    if key.is_empty()
        || key[0].is_ascii_digit()
        || !key.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_')
    {
        write(b"bsh: invalid name\r\n");
        return;
    }
    let mut next = [0; 256];
    let mut used = 0;
    for entry in strings(env) {
        if !entry.strip_prefix(key).is_some_and(|s| s.starts_with(b"=")) {
            append(&mut next, &mut used, entry);
        }
    }
    if let Some(item) = assignment {
        if !append(&mut next, &mut used, item) {
            write(b"bsh: environment full\r\n");
            return;
        }
    }
    *env = next;
}

fn search(cmd: &[u8], args: &[u8; 256], env: &[u8; 256]) -> i64 {
    if cmd.contains(&b'/') {
        return spawn_wait(cmd, args, env);
    }
    let Some(path) = getenv(env, b"PATH") else {
        return -2;
    };
    let mut buf = [0; 256];
    for dir in path.split(|&b| b == b':') {
        if dir.is_empty() {
            continue;
        }
        let n = dir.len();
        let end = n + 1 + cmd.len();
        if end > buf.len() {
            continue;
        }
        buf[..n].copy_from_slice(dir);
        buf[n] = b'/';
        buf[n + 1..end].copy_from_slice(cmd);
        let rc = spawn_wait(&buf[..end], args, env);
        if rc != -2 {
            return rc;
        }
    }
    -2
}
#[path = "../ec_cli.rs"]
mod ec_cli;
fn execute(line: &[u8], env: &mut [u8; 256]) {
    let mut words = line
        .split(|b| b.is_ascii_whitespace())
        .filter(|s| !s.is_empty());
    let Some(cmd) = words.next() else { return };
    if cmd == b"ip" {
        if ip::run(line).is_none() {
            write(b"ip: unavailable or invalid request\r\n")
        }
        return;
    }
    if cfg!(pi_lab) && cmd == b"motor-demo" {
        let mut tail=words.clone();
        let code=match (tail.next(),tail.next(),tail.next()){
            (Some(b"check-csp"),None,None)=>Some(97),
            (Some(b"stroke"),Some(b"confirm-local"),None)=>Some(98),
            _=>None,
        };
        if let Some(code)=code{
            if tempori::bootctl::request(code)!=0 {write(b"motor-demo: session failed\r\n")}
            return;
        }
    }
    if cfg!(pi_lab) && cmd == b"motor-demo" && words.clone().next()==Some(&b"set-csp"[..]) {
        if words.count()!=1 {write(b"usage: motor-demo set-csp\r\n");return;}
        if tempori::bootctl::request(96)!=0 {write(b"motor-demo: set-csp failed\r\n");}
        return;
    }
    if cmd == b"encoder" && cfg!(pi_lab) {
        let code = match words.next() {
            None => 94,
            Some(b"stop") => 95,
            _ => return,
        };
        write(if tempori::bootctl::request(code) == 0 {
            b"ok\r\n"
        } else {
            b"encoder: unavailable\r\n"
        });
        return;
    }
    if cmd == b"ecat-ctl" && cfg!(pi_lab) {
        let tail = &line[(cmd.as_ptr() as usize - line.as_ptr() as usize) + cmd.len()..];
        let Some(packet) = ec_cli::parse(tail) else {
            write(ec_cli::HELP);
            return;
        };
        if tempori::bootctl::request(90) != 0 {
            return;
        }
        for v in packet {
            for n in [v >> 4, v & 15] {
                if tempori::bootctl::request(160 + n as u64) != 0 {
                    write(b"ecat-ctl: control failed\n");
                    return;
                }
            }
        }
        if tempori::bootctl::request(91) != 0 {
            write(b"ecat-ctl: failed\n")
        }
        return;
    }
    if cmd == b"cd" {
        let path = words.next().unwrap_or(b"/");
        if words.next().is_some() {
            write(b"usage: cd [path]\r\n");
            return;
        }
        match tempori::chdir(path) {
            0 => (),
            -20 => write(b"cd: not a directory\r\n"),
            _ => write(b"cd: no such directory\r\n"),
        }
        return;
    }
    if cmd == b"start" && words.clone().eq([b"net".as_slice()]) && cfg!(pi_lab) {
        write(if tempori::bootctl::request(43) == 0 {
            b"starting\r\n"
        } else {
            b"net: failed\r\n"
        });
        return;
    }
    if cmd == b"wifijoin" && cfg!(pi_lab) && words.clone().next().is_none() {
        if tempori::bootctl::request(46) != 0 {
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
            if tempori::bootctl::request(128 + x as u64) != 0 {
                ok = false
            }
            n += 1;
        }
        let code = tempori::bootctl::request(if ok && n == 64 { 47 } else { 48 });
        if !ok || n != 64 || code != 0 {
            write(b"wifi: input rejected\n")
        }
        return;
    }
    if cfg!(pi_lab)
        && ((cmd == b"start" && words.clone().next() == Some(b"ethercatd" as &[u8]))
            || (cmd == b"ecprobe" && words.clone().next().is_some()))
    {
        let start = cmd == b"start";
        if start {
            words.next();
        }
        if let (Some(b"-i"), Some([d]), None) = (words.next(), words.next(), words.next())
            && d.is_ascii_digit()
        {
            let code = if start { 70 } else { 80 };
            write(
                if tempori::bootctl::request(code + u64::from(d - b'0')) == 0 {
                    b"ok\r\n"
                } else {
                    b"ethercat: unavailable\r\n"
                },
            )
        } else {
            write(b"usage: start ethercatd -i N | ecprobe -i N\r\n")
        }
        return;
    }
    if cmd == b"ecprobe" && cfg!(pi_lab) && words.clone().next().is_none() {
        if tempori::bootctl::request(45) != 0 {
            write(b"ec: probe unavailable\r\n")
        }
        return;
    }
    if cmd == b"wifiprobe" && cfg!(pi_lab) && words.clone().next().is_none() {
        if tempori::bootctl::request(44) != 0 {
            write(b"wifi: probe failed\r\n")
        }
        return;
    }
    if cmd == b"gpiotest" && words.clone().next().is_none() {
        if tempori::bootctl::request(42) != 0 {
            write(b"gpio: unavailable\r\n")
        }
        return;
    } else if cmd == b"imu" && words.clone().next().is_none() {
        if tempori::bootctl::request(41) != 0 {
            write(b"imu: unavailable\r\n")
        }
        return;
    }
    if matches!(cmd, b"start" | b"restart") && words.clone().next() == Some(b"i2cd" as &[u8]) {
        words.next();
        if let (Some(b"-i"), Some([d]), None) = (words.next(), words.next(), words.next())
            && d.is_ascii_digit()
        {
            let code = if cmd == b"start" { 50 } else { 60 };
            write(
                if tempori::bootctl::request(code + u64::from(d - b'0')) == 0 {
                    b"ok\r\n"
                } else {
                    b"service: failed\r\n"
                },
            );
        } else {
            write(b"usage: start|restart i2cd -i 0..9\r\n")
        }
        return;
    }
    if cmd == b"ps" {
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
            let mut pid = tempori::bootctl::request(16 + i as u64);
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
        return;
    }
    if matches!(cmd, b"enable" | b"start" | b"restart") {
        let k = match words.next() {
            Some(b"net" | b"virtio-netd" | b"netd" | b"udpd") => 0,
            Some(b"beacon") => 1,
            _ => {
                write(b"service: unknown\r\n");
                return;
            }
        };
        if words.next().is_some() {
            write(b"service: one name required\r\n");
            return;
        }
        let op = match cmd {
            b"enable" => 2,
            b"start" => 4,
            _ => 6,
        };
        write(if tempori::bootctl::request(op + k) == 0 {
            b"ok\r\n"
        } else {
            b"service: failed\r\n"
        });
        return;
    }
    if cmd == b"unset" {
        let key = words.next().unwrap_or(b"");
        if words.next().is_some() {
            write(b"usage: unset NAME\r\n");
            return;
        }
        update(env, key, None);
        return;
    }
    if let Some(i) = cmd.iter().position(|&b| b == b'=') {
        if words.next().is_some() {
            write(b"usage: NAME=value\r\n");
            return;
        }
        update(env, &cmd[..i], Some(cmd));
        return;
    }
    let mut args = [0; 256];
    let mut used = 0;
    for word in core::iter::once(cmd).chain(words) {
        if !append(&mut args, &mut used, word) {
            write(b"bsh: argv too long\r\n");
            return;
        }
    }
    match search(cmd, &args, env) {
        -2 => write(b"bsh: unknown command\r\n"),
        -8 => write(b"bsh: not executable\r\n"),
        -11 => write(b"bsh: child slot busy\r\n"),
        139 => write(b"bsh: child fault\r\n"),
        n if n < 0 => write(b"bsh: launch failed\r\n"),
        _ => {}
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn _start(start: &mut tempori::Start) -> ! {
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
                    execute(&line[..len], &mut start.env);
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
