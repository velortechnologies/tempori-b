//! Single EtherCAT datagram per exchange; no application profiles.
pub const MAX_DATA: usize = 1486;
pub const BASE: u64 = 32;
pub fn instance(path: &str) -> Option<u8> {
    let [n] = path
        .strip_prefix("/dev/ethercat")
        .or_else(|| path.strip_prefix("/bird/dev/ethercat"))?
        .as_bytes()
    else {
        return None;
    };
    n.is_ascii_digit().then(|| n - b'0')
}
pub fn valid(cmd: u8, n: usize) -> bool {
    (1..=14).contains(&cmd) && (1..=MAX_DATA).contains(&n)
}
#[cfg(target_os = "none")]
mod client {
    use super::super::{
        devfs,
        dynamic::*,
        process::now,
        shm::{Access::ReadWrite, Handle},
    };
    use super::*;
    pub struct Ethercat {
        pid: u64,
        page: *mut u8,
        live: bool,
    }
    impl Ethercat {
        /// One trusted scheduled client per process. Do not unmap the grant while in use.
        pub unsafe fn open(path: &str) -> Result<Self, u64> {
            let id = instance(path).ok_or(3u64)?;
            let end = now() + 500_000_000;
            send(0, devfs::OPEN | (BASE + id as u64))?;
            let pid = recv(0, end)?;
            if pid == u64::MAX {
                return Err(3);
            }
            let h = Handle::from_token(recv(pid, end)?)?;
            if h.pages()? != 1 {
                return Err(3);
            }
            Ok(Self {
                pid,
                page: h.map(ReadWrite)?,
                live: true,
            })
        }
        /// Lower 16 address bits go on the wire first. Result is the working counter.
        pub fn exchange(&mut self, cmd: u8, address: u32, data: &mut [u8]) -> Result<u16, u64> {
            if !self.live || !valid(cmd, data.len()) {
                return Err(3);
            }
            self.live = false;
            unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), self.page, data.len()) }
            core::sync::atomic::fence(core::sync::atomic::Ordering::Release);
            send(
                self.pid,
                cmd as u64 | (address as u64) << 8 | (data.len() as u64) << 40,
            )?;
            let res = recv(self.pid, now() + 200_000_000)?;
            self.live = true;
            if res >> 32 != 0 {
                return Err(res >> 32);
            }
            core::sync::atomic::fence(core::sync::atomic::Ordering::Acquire);
            unsafe {
                core::ptr::copy_nonoverlapping(self.page.add(2048), data.as_mut_ptr(), data.len())
            }
            Ok(res as u16)
        }
    }
}
#[cfg(target_os = "none")]
pub use client::Ethercat;
#[cfg(test)]
#[test]
fn paths() {
    for d in 0..10 {
        let mut p = *b"/dev/ethercat0";
        p[13] += d;
        assert_eq!(instance(core::str::from_utf8(&p).unwrap()), Some(d))
    }
    assert_eq!(instance("/bird/dev/ethercat9"), Some(9));
    for p in [
        "/dev/ethercat",
        "/dev/ethercat00",
        "/dev/ethercatX",
        "/dev/ethercat1/",
        "/dev/ethercat0/..",
    ] {
        assert_eq!(instance(p), None)
    }
    assert!(valid(7, 1486));
    assert!(!valid(7, 1487));
    assert!(!valid(7, 0));
    assert!(!valid(15, 1));
}
