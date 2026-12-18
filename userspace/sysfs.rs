//! Text and namespace live only in EL0. Records are independent samples.
use super::Backend;
pub struct Sys;
fn metric(key: u64, id: u64) -> i64 {
    super::metric_call(key, id)
}
fn count() -> usize {
    metric(0, 0).clamp(1, 8) as usize
}
const IDS: [&[u8]; 8] = [b"0", b"1", b"2", b"3", b"4", b"5", b"6", b"7"];
fn id(name: &[u8]) -> Option<u64> {
    IDS[..count()]
        .iter()
        .position(|&i| i == name)
        .map(|i| i as u64)
}
fn bare(i: u64) -> bool {
    metric(1, i) == 4
}
enum Node<'a> {
    Dir(&'a [&'a [u8]], bool),
    Text(&'a [u8]),
    Number(i64),
    Name(u64),
}
fn lookup(p: &[u8]) -> Option<Node<'static>> {
    use Node::*;
    Some(match p {
        b"/" if tempori::net::devices() != 0 => Dir(
            &[
                b"cpu",
                b"memory",
                b"irq",
                b"processes",
                b"drivers",
                b"bare",
                b"net",
            ],
            true,
        ),
        b"/net" if tempori::net::devices() != 0 => {
            Dir(&[b"link", b"addr", b"route", b"neigh"], false)
        }
        b"/" => Dir(
            &[
                b"cpu",
                b"memory",
                b"irq",
                b"processes",
                b"drivers",
                b"bare",
                b"usb",
            ],
            true,
        ),
        b"/cpu" => Dir(&IDS[..count()], false),
        b"/memory" => Dir(&[b"free_pages", b"bytes"], false),
        b"/memory/free_pages" => Number(metric(2, 0)),
        b"/memory/bytes" => Number(metric(3, 0)),
        b"/irq" => Dir(&[b"timer_cpu0"], false),
        b"/irq/timer_cpu0" => Number(metric(4, 0)),
        b"/processes" => Dir(&[b"dynamic_slots_used"], false),
        b"/processes/dynamic_slots_used" => Number(metric(5, 0)),
        b"/drivers" => Dir(&[b"leases"], false),
        b"/drivers/leases" => Number(metric(6, 0)),
        // USB sketch stubs (paths match `tempori::usb::vfs_names`). Live register
        // / metric keys are not wired yet — see docs/usb-vfs.md.
        b"/usb" => Dir(&[b"controllers", b"devices"], true),
        b"/usb/controllers" => Dir(&[b"0"], true),
        b"/usb/controllers/0" => Text(b"stub"),
        b"/usb/devices" => Dir(&[b"usb1"], true),
        b"/usb/devices/usb1" => Dir(&[b"usb1-1"], true),
        b"/usb/devices/usb1-1" => Text(b"stub"),
        b"/usb/devices/usb1-1.1" => Text(b"stub"),
        _ if p.starts_with(b"/bare/") => {
            let mut parts = p[6..].split(|&c| c == b'/');
            let i = id(parts.next()?)?;
            if !bare(i) {
                return None;
            }
            let state = metric(7, i);
            let key = parts.next();
            if parts.next().is_some() {
                return None;
            }
            match key {
                None => Dir(
                    &[
                        b"state",
                        b"name",
                        b"version",
                        b"heartbeat",
                        b"channels",
                        b"locked",
                        b"staged",
                    ],
                    false,
                ),
                Some(b"state") => Text(match state {
                    0 => b"parked",
                    1 => b"running",
                    2 => b"exited",
                    3 => b"fault",
                    4 => b"nonzero",
                    6 => b"loaded",
                    _ => b"failed",
                }),
                Some(b"name") => Name(i),
                Some(b"version") => Number(metric(13, i)),
                Some(b"heartbeat") => Number(metric(9, i)),
                Some(b"locked") => Number(metric(14, i)),
                Some(b"staged") => Number(metric(15, i)),
                Some(b"channels") => Text(if state == 0 {
                    b"none"
                } else {
                    b"0:commands 1:events 2:image 3:mailbox"
                }),
                _ => return None,
            }
        }
        b"/bare" => Dir(&IDS[..count()], true),
        _ if p.starts_with(b"/cpu/") => {
            let i = id(&p[5..])?;
            Text(if i == 0 {
                b"housekeeping"
            } else {
                match metric(1, i) {
                    1 => b"shared",
                    2 => b"isolated",
                    3 => b"dedicated",
                    4 => b"bare",
                    _ => return None,
                }
            })
        }
        _ => return None,
    })
}
impl Backend for Sys {
    fn list(&self, p: &[u8], i: u64, out: &mut [u8]) -> i64 {
        let Some(node) = lookup(p) else { return -2 };
        let Node::Dir(names, dirs) = node else {
            return -20;
        };
        let Some(&name) = names
            .iter()
            .filter(|s| p != b"/bare" || id(s).is_some_and(bare))
            .nth(i as usize)
        else {
            return 0;
        };
        if out.len() < name.len() {
            return -34;
        }
        out[..name.len()].copy_from_slice(name);
        name.len() as i64 + if dirs { 65536 } else { 0 }
    }
    fn read(&self, p: &[u8], offset: u64, out: &mut [u8]) -> i64 {
        if let Some(field) = p.strip_prefix(b"/net/") {
            let Ok(field) = core::str::from_utf8(field) else {
                return -2;
            };
            if !matches!(field, "link" | "addr" | "route" | "neigh") {
                return -2;
            }
            let mut data = [0; 1024];
            let mut len = 0;
            let mask = tempori::net::devices();
            if mask == 0 {
                return -2;
            }
            for i in 0..2 {
                if mask & (1 << i) != 0 {
                    len += tempori::net::render(i, field, &mut data[len..]);
                }
            }
            let src = data[..len].get(offset as usize..).unwrap_or_default();
            let n = out.len().min(src.len());
            out[..n].copy_from_slice(&src[..n]);
            return n as i64;
        }
        let mut buf = [0u8; 64];
        let n = match lookup(p) {
            None => return -2,
            Some(Node::Dir(..)) => return -21,
            Some(Node::Name(i)) => {
                let len = metric(8, i);
                if !(1..=24).contains(&len) {
                    return 0;
                }
                for k in 0..3 {
                    buf[k * 8..k * 8 + 8].copy_from_slice(&metric(10 + k as u64, i).to_le_bytes())
                }
                if !buf[..len as usize]
                    .iter()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(c))
                {
                    return -5;
                }
                len as usize
            }
            Some(Node::Text(s)) => {
                buf[..s.len()].copy_from_slice(s);
                s.len()
            }
            Some(Node::Number(mut v)) => {
                if v < 0 {
                    return -5;
                }
                let mut k = 0;
                loop {
                    buf[k] = b'0' + (v % 10) as u8;
                    k += 1;
                    v /= 10;
                    if v == 0 {
                        break;
                    }
                }
                buf[..k].reverse();
                k
            }
        };
        buf[n] = b'\n';
        let rest = buf[..=n].get(offset as usize..).unwrap_or_default();
        let size = rest.len().min(out.len());
        out[..size].copy_from_slice(&rest[..size]);
        size as i64
    }
}
