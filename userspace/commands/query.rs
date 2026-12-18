use core::{fmt::Write, net::Ipv4Addr};
use tempori::{bootctl::request, net::Text, write};
type Result<T> = core::result::Result<T, i64>;
fn ask(op: u64, ip: Ipv4Addr, port: u16, data: &[u8], out: &mut [u8]) -> Result<usize> {
    if data.len() > 250 {
        return Err(3);
    }
    if request(100) != 0 {
        return Err(1);
    }
    for b in ip
        .octets()
        .into_iter()
        .chain(port.to_be_bytes())
        .chain(data.iter().copied())
    {
        for n in [b >> 4, b & 15] {
            if request(108 + u64::from(n)) != 0 {
                return Err(1);
            }
        }
    }
    let rc = request(op);
    if rc != 0 {
        return Err(-rc);
    }
    loop {
        let code = request(101);
        if code == 0 {
            continue;
        }
        if code & 255 != 1 {
            return Err(code.abs());
        }
        let len = (code >> 8) as usize;
        for chunk in out.get_mut(..len).ok_or(4)?.chunks_mut(7) {
            let v = request(102);
            if v < 0 {
                return Err(1);
            }
            chunk.copy_from_slice(&v.to_le_bytes()[..chunk.len()]);
        }
        return Ok(len);
    }
}
fn resolve(host: &str, server: Option<&str>) -> Result<Ipv4Addr> {
    let ip = if let Some(ip) = server {
        ip.parse().map_err(|_| 3)?
    } else {
        let ip = request(107);
        if ip <= 0 {
            return Err(11);
        }
        Ipv4Addr::from(ip as u32)
    };
    let mut a = [0u8; 4];
    if ask(104, ip, 53, host.as_bytes(), &mut a)? != 4 {
        return Err(10);
    }
    Ok(a.into())
}
fn execute(cmd: &str, line: &str) -> Result<()> {
    let mut b = [0; 128];
    let mut text = Text(&mut b, 0);
    let mut words = line.split_ascii_whitespace();
    let first = words.next().ok_or(3)?;
    if cmd == "nc" && first == "-l" {
        let port = words
            .next()
            .and_then(|w| w.parse::<u16>().ok())
            .filter(|p| *p != 0)
            .ok_or(3)?;
        let data = words
            .next()
            .map(|w| &line.as_bytes()[w.as_ptr() as usize - line.as_ptr() as usize..])
            .unwrap_or_default();
        let mut out = [0; 1024];
        let n = ask(124, Ipv4Addr::UNSPECIFIED, port, data, &mut out)?;
        for b in &mut out[..n] {
            if !(32..127).contains(b) {
                *b = b'.'
            }
        }
        write(&out[..n]);
        write(b"\r\n");
        return Ok(());
    }
    let udp = cmd == "nc" && first == "-u";
    let host = if udp { words.next().ok_or(3)? } else { first };
    if cmd == "nslookup" {
        let server = words.next();
        if words.next().is_some() {
            return Err(3);
        }
        let ip = resolve(host, server)?;
        let _ = write!(text, "{ip}\r\n");
    } else {
        let port = if cmd == "nc" {
            words
                .next()
                .ok_or(3)?
                .parse::<u16>()
                .ok()
                .filter(|v| *v != 0)
                .ok_or(3)?
        } else {
            if words.next().is_some() {
                return Err(3);
            }
            0
        };
        let ip = match host.parse::<Ipv4Addr>() {
            Ok(ip) => ip,
            Err(_) => resolve(host, None)?,
        };
        if cmd == "ping" {
            let mut time = [0; 8];
            ask(103, ip, 0, &[], &mut time)?;
            let us = u64::from_le_bytes(time) / 1000;
            let _ = write!(
                text,
                "reply from {ip}: {}.{:03} ms\r\n",
                us / 1000,
                us % 1000
            );
        } else {
            let data = words
                .next()
                .map(|w| &line.as_bytes()[w.as_ptr() as usize - line.as_ptr() as usize..])
                .unwrap_or_default();
            let mut out = [0; 1024];
            let n = ask(if udp { 105 } else { 106 }, ip, port, data, &mut out)?;
            if data.is_empty() && !udp {
                write(b"connected\r\n")
            } else {
                // A remote reply must not inject terminal commands or escape codes.
                for c in &mut out[..n] {
                    if !(32..127).contains(c) {
                        *c = b'.'
                    }
                }
                write(&out[..n]);
                write(b"\r\n");
            }
            return Ok(());
        }
    }
    let n = text.1;
    write(&b[..n]);
    Ok(())
}
pub fn run(cmd: &str, args: &[u8]) {
    if let Err(e) = execute(cmd, core::str::from_utf8(args).unwrap_or("")) {
        write(match e {
            2 => b"network busy\r\n",
            4 => b"reply too large\r\n",
            6 => b"timeout\r\n",
            8 => b"no route\r\n",
            9 => b"connection reset\r\n",
            10 => b"DNS error\r\n",
            11 => b"no DNS server\r\n",
            3 if cmd == "ping" => b"usage: ping HOST\r\n",
            3 if cmd == "nslookup" => b"usage: nslookup NAME [SERVER]\r\n",
            3 => b"usage: nc [-u] HOST PORT [TEXT] | nc -l PORT [TEXT]\r\n",
            _ => b"network unavailable\r\n",
        });
    }
}
