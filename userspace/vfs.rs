//! Synchronous boot client. All mount and backend decisions belong to vfsd.
use super::{Selector, sysno::boot};
use super::{call, call_boot, raw_spawn};
fn request(op: Selector, p: &[u8], i: u64, out: &mut [u8]) -> i64 {
    call(
        op,
        p.as_ptr() as u64,
        p.len() as u64,
        i,
        out.as_mut_ptr() as u64,
        out.len() as u64,
    )
}
fn dir(p: &[u8]) -> Result<(), i64> {
    let n = request(Selector::VFS_READ_DIR, p, 0, &mut [0; 256]);
    if n < 0 { Err(n) } else { Ok(()) }
}
pub fn readlink(path: &[u8], out: &mut [u8]) -> i64 {
    walk(path, false, |p| request(Selector::VFS_READLINK, p, 0, out))
}
fn resolve(path: &[u8], op: impl FnOnce(&[u8]) -> i64) -> i64 {
    walk(path, true, op)
}
fn walk(path: &[u8], follow: bool, op: impl FnOnce(&[u8]) -> i64) -> i64 {
    if path.is_empty() || path.contains(&0) {
        return -2;
    }
    let mut buf = [0u8; 256];
    let mut n = 1;
    if path[0] != b'/' {
        let r = call_boot(
            boot::Selector::SDK_PATH_GET,
            buf.as_mut_ptr() as u64,
            0,
            0,
            0,
            0,
        );
        if r < 0 {
            return r;
        }
        n = buf.iter().position(|&b| b == 0).unwrap_or(256).max(1);
    }
    buf[0] = b'/';
    let mut hops = 0;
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
                // Virtual links are absolute. Follow intermediate links even
                // for readlink, but never dereference its final component.
                if follow || parts.peek().is_some() {
                    while buf[..n].starts_with(b"/bird/proc/")
                        && buf[..n].windows(4).any(|w| w == b"/fd/")
                    {
                        let mut target = [0; 256];
                        let k = request(Selector::VFS_READLINK, &buf[..n], 0, &mut target);
                        if k == -22 {
                            break;
                        }
                        if k < 0 {
                            return k;
                        }
                        hops += 1;
                        if hops > 8 {
                            return -40;
                        }
                        if !(1..256).contains(&k) || target[0] != b'/' {
                            return -22;
                        }
                        n = k as usize;
                        buf[..n].copy_from_slice(&target[..n]);
                    }
                }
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
        call_boot(
            boot::Selector::SDK_PATH_SET,
            cwd.as_ptr() as u64,
            0,
            0,
            0,
            0,
        )
    })
}
pub fn read_dir(path: &[u8], i: u64, out: &mut [u8]) -> i64 {
    resolve(path, |p| request(Selector::VFS_READ_DIR, p, i, out))
}
pub fn read_at(path: &[u8], i: u64, out: &mut [u8]) -> i64 {
    resolve(path, |p| request(Selector::VFS_READ, p, i, out))
}
pub fn spawn_wait(path: &[u8], args: &[u8; 256], env: &[u8; 256]) -> i64 {
    resolve(path, |p| raw_spawn(p, args, env))
}
