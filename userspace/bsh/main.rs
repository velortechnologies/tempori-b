#![no_std]
#![no_main]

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
fn execute(line: &[u8], env: &mut [u8; 256]) {
    let mut words = line
        .split(|b| b.is_ascii_whitespace())
        .filter(|s| !s.is_empty());
    let Some(cmd) = words.next() else { return };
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
    if cmd == b"unset" {
        let key = words.next().unwrap_or(b"");
        if words.next().is_some() {
            write(b"usage: unset NAME\r\n");
            return;
        }
        update(env, key, None);
        return;
    }
    if let Some(i) = cmd.iter().position(|&b| b == b'=')
        && !cmd[..i].contains(&b'/')
    {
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
