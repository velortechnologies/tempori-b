use super::tempori::{net::*, write};
use core::net::Ipv4Addr;
fn cidr(s: &str) -> Option<([u8; 4], u8)> {
    if s == "default" {
        return Some(([0; 4], 0));
    }
    let (a, b) = s.split_once('/')?;
    Some((a.parse::<Ipv4Addr>().ok()?.octets(), b.parse().ok()?))
}
pub fn run(line: &[u8]) -> Option<()> {
    let mut args = core::str::from_utf8(line).ok()?.split_ascii_whitespace();
    args.next()?;
    let what = args.next().unwrap_or("link");
    let api = Network::open("/bird/dev/net").ok()?;
    let Some(action) = args.next() else {
        if !matches!(what, "addr" | "link" | "route" | "neigh") {
            return None;
        }
        let mut buf = [0; 512];
        let set = devices();
        for i in 0..2 {
            if set & (1 << i) != 0 {
                let n = render(i, what, &mut buf);
                write(&buf[..n]);
            }
        }
        return Some(());
    };
    let mut gw = [0; 4];
    let (op, (ip, bits)) = match (what, action) {
        ("addr", "add" | "replace") => (1, cidr(args.next()?)?),
        ("addr", "auto") => (2, ([0; 4], 0)),
        ("route", "add") => {
            let a = cidr(args.next()?)?;
            if args.next()? != "via" {
                return None;
            }
            gw = args.next()?.parse::<Ipv4Addr>().ok()?.octets();
            (3, a)
        }
        ("route", "del") => (4, cidr(args.next()?)?),
        _ => return None,
    };
    if args.next()? != "dev" {
        return None;
    }
    let name = args.next()?;
    let i = NAMES.iter().position(|v| *v == name)?;
    if args.next().is_some() {
        return None;
    }
    api.change(op, i as u8, ip, bits, gw).ok()?;
    write(b"ok\r\n");
    Some(())
}
