//! CPU0 synchronous session: shell, resident server and the active child.
//! Local IDs do not authorize any dynamic scheduler operation.
use super::{Backend, entry};
pub(super) struct Proc(pub u64);
fn decimal(mut v: u64, b: &mut [u8; 20]) -> &[u8] {
    let mut i = 20;
    loop {
        i -= 1;
        b[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            return &b[i..];
        }
    }
}
fn query(op: u64, pid: u64, key: u64, out: &mut [u8]) -> i64 {
    let mut v = op;
    unsafe {
        core::arch::asm!("svc #26",in("x8")crate::sysno::Selector::FD_INSPECT as u64,inlateout("x0")v,inlateout("x1")pid=>_,in("x2")key,in("x3")out.as_mut_ptr(),in("x4")out.len())
    }
    v as i64
}
fn number(op: u64, pid: u64, key: u64) -> Option<u64> {
    let mut word = [0; 8];
    (query(op, pid, key, &mut word) == 8).then(|| u64::from_le_bytes(word))
}
fn id(s: &[u8]) -> Option<u64> {
    let n = core::str::from_utf8(s).ok()?.parse().ok()?;
    (s == decimal(n, &mut [0; 20])).then_some(n)
}
impl Proc {
    fn node(&self, p: &[u8]) -> Option<(u64, &'static str, Option<u64>)> {
        let mut it = p.strip_prefix(b"/")?.split(|&b| b == b'/');
        let first = it.next()?;
        let pid = if first == b"self" { self.0 } else { id(first)? };
        if it.next()? != b"fd" {
            return None;
        }
        let fd = match it.next() {
            None => None,
            Some(k) => Some(id(k)?),
        };
        if it.next().is_some() {
            return None;
        }
        if first != b"self" && query(1, pid, 0, &mut []) == 0 {
            Some((pid, "dynamic", fd))
        } else if pid == 1 || pid == 2 || pid == self.0 {
            Some((pid, "boot", fd))
        } else {
            None
        }
    }
    pub(super) fn link(&self, p: &[u8], out: &mut [u8]) -> i64 {
        let Some((pid, "dynamic", Some(fd))) = self.node(p) else {
            return -22;
        };
        let n = query(3, pid, fd, out);
        if n > 0 && out[0] != b'/' { -22 } else { n }
    }

    fn parse(&self, p: &[u8]) -> Option<(u64, bool)> {
        let body = p.strip_prefix(b"/")?;
        let key = body.strip_suffix(b"/status").unwrap_or(body);
        if let Some(pid) = id(key)
            && query(1, pid, 0, &mut []) == 0
        {
            return Some((pid, key.len() != body.len()));
        }
        let pid = match key {
            b"self" => self.0,
            b"1" => 1,
            b"2" => 2,
            other if other == decimal(self.0, &mut [0; 20]) => self.0,
            _ => return None,
        };
        Some((pid, key.len() != body.len()))
    }
}
impl Backend for Proc {
    fn list(&self, p: &[u8], i: u64, out: &mut [u8]) -> i64 {
        if let Some((pid, kind, fd)) = self.node(p) {
            if fd.is_some() {
                return -20;
            }
            if kind == "boot" {
                return 0;
            }
            return number(2, pid, i).map_or(0, |n| entry(decimal(n, &mut [0; 20]), false, out));
        }
        if p == b"/" {
            let child = self.0 > 2 && query(1, self.0, 0, &mut []) != 0;
            return match i {
                0 => entry(b"self", true, out),
                1 => entry(b"1", true, out),
                2 => entry(b"2", true, out),
                3 if child => entry(decimal(self.0, &mut [0; 20]), true, out),
                _ => number(0, 0, i - 3 - u64::from(child))
                    .map_or(0, |n| entry(decimal(n, &mut [0; 20]), true, out)),
            };
        }
        match self.parse(p) {
            None => -2,
            Some((_, true)) => -20,
            Some(_) if i == 1 => entry(b"fd", true, out),
            Some(_) if i == 0 => entry(b"status", false, out),
            _ => 0,
        }
    }
    fn read(&self, p: &[u8], i: u64, out: &mut [u8]) -> i64 {
        if p == b"/" {
            return -21;
        }
        if let Some((pid, _, fd)) = self.node(p) {
            let Some(fd) = fd else { return -21 };
            let mut target = [0; 256];
            let n = query(3, pid, fd, &mut target);
            if n < 0 {
                return n;
            }
            if target[0] == b'/' {
                return -40;
            }
            target[n as usize] = b'\n';
            let data = target[..n as usize + 1]
                .get(i as usize..)
                .unwrap_or_default();
            let k = data.len().min(out.len());
            out[..k].copy_from_slice(&data[..k]);
            return k as i64;
        }
        let Some((pid, file)) = self.parse(p) else {
            return -2;
        };
        if !file {
            return -21;
        }
        let mut b = [0; 96];
        let mut d = [0; 20];
        let mut n = 0;
        let state: &[u8] = if p != b"/self/status" && query(1, pid, 0, &mut []) == 0 {
            b"scheduled"
        } else if pid == 2 {
            b"serving"
        } else if pid == self.0 {
            b"waiting-rpc"
        } else {
            b"waiting-child"
        };
        for s in [
            b"Pid: " as &[u8],
            decimal(pid, &mut d),
            if state == b"scheduled" {
                b"\nState: " as &[u8]
            } else {
                b"\nCPU: 0\nState: "
            },
            state,
            b"\n",
        ] {
            b[n..n + s.len()].copy_from_slice(s);
            n += s.len();
        }
        let src = b[..n].get(i as usize..).unwrap_or_default();
        let len = src.len().min(out.len());
        out[..len].copy_from_slice(&src[..len]);
        len as i64
    }
}
