//! Single EtherCAT datagram per exchange; no application profiles.
pub const MAX_DATA: usize = 1486;
#[path = "ec_plan.rs"]
pub mod plan;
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
#[path = "ec_api.rs"]
mod api;
pub use api::*;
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
    include!("ec_methods.rs");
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
        pub fn start_cycle(&mut self) -> Result<(), u64> {
            self.exchange(BEGIN, 0, &mut [0]).map(|_| ())
        }
        pub fn stop_cycle(&mut self) -> Result<(), u64> {
            self.exchange(END, 0, &mut [0]).map(|_| ())
        }
        pub fn publish(&mut self, output: &[u8; 44]) -> Result<(), u64> {
            self.exchange(PUBLISH, 0, &mut output.clone()).map(|_| ())
        }
        pub fn snapshot(&mut self) -> Result<ProcessImage, u64> {
            let mut b = [0; 113];
            self.exchange(SNAPSHOT, 0, &mut b)?;
            ProcessImage::decode(&b)
        }
        pub fn scan(&mut self) -> Result<u16, u64> {
            let mut b = [0; 2];
            self.exchange(SCAN, 0, &mut b)
        }
        pub fn state(&mut self, pos: u8) -> Result<Status, u64> {
            let mut b = [0; 6];
            self.exchange(STATUS, pos as u32, &mut b)?;
            Ok(Status {
                raw: u16::from_le_bytes([b[0], b[1]]),
                code: u16::from_le_bytes([b[4], b[5]]),
            })
        }
        pub fn device(&mut self, position: u8) -> Result<Device, u64> {
            let mut b = [0; 24];
            self.exchange(INFO, position as u32, &mut b)?;
            let w = |i: usize| u16::from_le_bytes(b[i..i + 2].try_into().unwrap());
            let d = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
            Ok(Device {
                position,
                station: w(0),
                alias: w(2),
                vendor: d(4),
                product: d(8),
                revision: d(12),
                serial: d(16),
                protocols: w(20),
                features: w(22),
            })
        }
        pub fn set_state(&mut self, state: BusState) -> Result<u16, u64> {
            self.exchange(SET, state as u32, &mut [0])
        }
        pub fn sdo_read(
            &mut self,
            pos: u8,
            index: u16,
            sub: u8,
            out: &mut [u8; 4],
        ) -> Result<usize, u64> {
            let mut b = [0; 5];
            self.exchange(
                UPLOAD,
                pos as u32 | ((index as u32) << 8) | ((sub as u32) << 24),
                &mut b,
            )?;
            if !(1..=4).contains(&b[0]) {
                return Err(3);
            }
            out.copy_from_slice(&b[1..]);
            Ok(b[0] as usize)
        }
        pub fn sdo_write(&mut self, pos: u8, index: u16, sub: u8, data: &[u8]) -> Result<(), u64> {
            if !(1..=4).contains(&data.len()) {
                return Err(3);
            }
            let mut b = [0; 4];
            b[..data.len()].copy_from_slice(data);
            self.exchange(
                DOWNLOAD,
                pos as u32 | ((index as u32) << 8) | ((sub as u32) << 24),
                &mut b[..data.len()],
            )?;
            Ok(())
        }
        /// Restricted device ABI. Only raw BRD AL Status remains for ecprobe.
        pub fn exchange(&mut self, cmd: u8, address: u32, data: &mut [u8]) -> Result<u16, u64> {
            if !self.live || !allowed(cmd, address, data.len()) {
                return Err(8);
            }
            self.live = false;
            unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), self.page, data.len()) }
            core::sync::atomic::fence(core::sync::atomic::Ordering::Release);
            send(
                self.pid,
                cmd as u64 | (address as u64) << 8 | (data.len() as u64) << 40,
            )?;
            let res = recv(self.pid, now() + 2_500_000_000)?;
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
}
