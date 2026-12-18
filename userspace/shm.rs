//! Dynamic profile. Explicit process-scoped lifetime: dropping a number
//! does not close it. Transmit the grantee's token, never the owner's.
use super::Selector;
use super::{caps::invoke, process::Pid};
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(transparent)]
pub struct Handle(u64);
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u64)]
pub enum Access {
    Read = 0,
    ReadWrite = 1,
}
pub fn create(pages: usize) -> Result<Handle, u64> {
    invoke(Selector::SHM_CREATE, pages as u64, 0, 0).map(Handle)
}
impl Handle {
    /// Receiving the number is not sufficient: verify it against the current PID.
    pub fn from_token(token: u64) -> Result<Self, u64> {
        let h = Self(token);
        h.pages()?;
        Ok(h)
    }
    pub fn token(self) -> u64 {
        self.0
    }
    pub fn pages(self) -> Result<usize, u64> {
        invoke(Selector::SHM_PAGES, self.0, 0, 0).map(|p| p as usize)
    }
    /// Atomically grant and enqueue the recipient token on the PID lane.
    pub fn send_to(self, pid: Pid, access: Access) -> Result<(), u64> {
        invoke(Selector::SHM_SEND, self.0, pid, access as u64).map(|_| ())
    }
    pub fn grant(self, pid: Pid, access: Access) -> Result<Self, u64> {
        invoke(Selector::SHM_GRANT, self.0, pid, access as u64).map(Handle)
    }
    /// Base address only. Use explicit interprocess synchronization. Pointers
    /// become invalid on unmap, close, revocation or owner exit. Never retain
    /// Rust references across these events, even when the VA is reused.
    pub fn map(self, access: Access) -> Result<*mut u8, u64> {
        invoke(Selector::SHM_MAP, self.0, access as u64, 0).map(|v| v as *mut u8)
    }
    pub fn unmap(self) -> Result<(), u64> {
        invoke(Selector::SHM_UNMAP, self.0, 0, 0).map(|_| ())
    }
    pub fn revoke(self, pid: Pid) -> Result<(), u64> {
        invoke(Selector::SHM_REVOKE, self.0, pid, 0).map(|_| ())
    }
    /// Closing the owner handle destroys the object and all grants.
    pub fn close(self) -> Result<(), u64> {
        invoke(Selector::SHM_CLOSE, self.0, 0, 0).map(|_| ())
    }
}
