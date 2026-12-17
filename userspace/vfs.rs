//! Read-only shell VFS. Each mount occupies one root component.
use super::{call, raw_dir, raw_read, raw_spawn};
pub trait Backend: Sync {
    fn list(&self, path: &[u8], index: u64, out: &mut [u8]) -> i64;
    fn read(&self, path: &[u8], offset: u64, out: &mut [u8]) -> i64;
}
struct Boot;
impl Backend for Boot {
    fn list(&self, p: &[u8], i: u64, o: &mut [u8]) -> i64 {
        raw_dir(p, i, o)
    }
    fn read(&self, p: &[u8], i: u64, o: &mut [u8]) -> i64 {
        raw_read(p, i, o)
    }
}
#[path = "sysfs.rs"]
mod sysfs;
struct Bird;
impl Bird {
    fn sys_path(p: &[u8]) -> Option<&[u8]> {
        if p == b"/sys" {
            Some(b"/")
        } else {
            p.strip_prefix(b"/sys").filter(|s| s.starts_with(b"/"))
        }
    }
}
impl Backend for Bird {
    fn list(&self, p: &[u8], i: u64, out: &mut [u8]) -> i64 {
        if p == b"/" {
            if i != 0 {
                return 0;
            }
            if out.len() < 3 {
                return -34;
            }
            out[..3].copy_from_slice(b"sys");
            return 65536 + 3;
        }
        Self::sys_path(p).map_or(-2, |tail| sysfs::Sys.list(tail, i, out))
    }
    fn read(&self, p: &[u8], offset: u64, out: &mut [u8]) -> i64 {
        if p == b"/" {
            return -21;
        }
        Self::sys_path(p).map_or(-2, |tail| sysfs::Sys.read(tail, offset, out))
    }
}
static MOUNTS: &[(&[u8], &dyn Backend)] = &[(b"bird", &Bird)];
fn route(p: &[u8]) -> (&'static dyn Backend, &[u8], bool) {
    for &(name, fs) in MOUNTS {
        if let Some(tail) = p[1..].strip_prefix(name) {
            if tail.is_empty() {
                return (fs, b"/", false);
            }
            if tail[0] == b'/' {
                return (fs, tail, false);
            }
        }
    }
    (&Boot, p, true)
}
fn dir(p: &[u8]) -> Result<(), i64> {
    let (fs, tail, _) = route(p);
    let n = fs.list(tail, 0, &mut [0; 256]);
    if n < 0 { Err(n) } else { Ok(()) }
}
fn resolve(path: &[u8], op: impl FnOnce(&[u8]) -> i64) -> i64 {
    if path.is_empty() || path.contains(&0) {
        return -2;
    }
    let mut buf = [0u8; 256];
    let mut n = 1;
    if path[0] != b'/' {
        let r = call(12, buf.as_mut_ptr() as u64, 0, 0, 0, 0);
        if r < 0 {
            return r;
        }
        n = buf.iter().position(|&b| b == 0).unwrap_or(256).max(1);
    }
    buf[0] = b'/';
    let mut parts = path.split(|&v| v == b'/').peekable();
    while let Some(c) = parts.next() {
        match c {
            b"" | b"." => (),
            b".." => {
                n = buf[..n]
                    .iter()
                    .rposition(|&v| v == b'/')
                    .unwrap_or(0)
                    .max(1)
            }
            _ => {
                if n + c.len() + usize::from(n > 1) >= 256 {
                    return -36;
                }
                if n > 1 {
                    buf[n] = b'/';
                    n += 1;
                }
                buf[n..n + c.len()].copy_from_slice(c);
                n += c.len();
                if parts.peek().is_some()
                    && let Err(e) = dir(&buf[..n])
                {
                    return e;
                }
            }
        }
    }
    op(&buf[..n])
}
pub fn chdir(path: &[u8]) -> i64 {
    resolve(path, |p| {
        if let Err(e) = dir(p) {
            return e;
        }
        let mut cwd = [0; 256];
        cwd[..p.len()].copy_from_slice(p);
        call(13, cwd.as_ptr() as u64, 0, 0, 0, 0)
    })
}
pub fn read_dir(path: &[u8], i: u64, out: &mut [u8]) -> i64 {
    resolve(path, |p| {
        let (fs, t, _) = route(p);
        if p == b"/" {
            if let Some(&(name, _)) = MOUNTS.get(i as usize) {
                if name.len() > out.len() {
                    return -34;
                }
                out[..name.len()].copy_from_slice(name);
                return 65536 + name.len() as i64;
            }
            return fs.list(t, i - MOUNTS.len() as u64, out);
        }
        fs.list(t, i, out)
    })
}
pub fn read_at(path: &[u8], i: u64, out: &mut [u8]) -> i64 {
    resolve(path, |p| {
        let (fs, t, _) = route(p);
        fs.read(t, i, out)
    })
}
pub fn spawn_wait(path: &[u8], args: &[u8; 256], env: &[u8; 256]) -> i64 {
    resolve(path, |p| {
        if route(p).2 {
            raw_spawn(p, args, env)
        } else {
            -2
        }
    })
}
