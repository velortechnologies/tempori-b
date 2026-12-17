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
impl Proc {
    fn parse(&self, p: &[u8]) -> Option<(u64, bool)> {
        let body = p.strip_prefix(b"/")?;
        let key = body.strip_suffix(b"/status").unwrap_or(body);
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
        if p == b"/" {
            return match i {
                0 => entry(b"self", true, out),
                1 => entry(b"1", true, out),
                2 => entry(b"2", true, out),
                3 if self.0 > 2 => entry(decimal(self.0, &mut [0; 20]), true, out),
                _ => 0,
            };
        }
        match self.parse(p) {
            None => -2,
            Some((_, true)) => -20,
            Some(_) if i == 0 => entry(b"status", false, out),
            _ => 0,
        }
    }
    fn read(&self, p: &[u8], i: u64, out: &mut [u8]) -> i64 {
        if p == b"/" {
            return -21;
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
        let state: &[u8] = if pid == 2 {
            b"serving"
        } else if pid == self.0 {
            b"waiting-rpc"
        } else {
            b"waiting-child"
        };
        for s in [
            b"Pid: " as &[u8],
            decimal(pid, &mut d),
            b"\nCPU: 0\nState: ",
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
