//! Level-triggered, process-local descriptors for scheduled EL0.
//! Ownership is explicit: close each FD once. Copying an FD does not duplicate it.
use super::Selector;
use super::{caps::invoke, dynamic::Interrupt};
type Result<T> = core::result::Result<T, u64>;
pub const READABLE: u32 = 1;
pub const WRITABLE: u32 = 2;
pub const ERROR: u32 = 4;
pub const HANGUP: u32 = 8;
pub const CAPACITY: usize = 16;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Fd(u64);
#[derive(Clone, Copy, Debug, Eq, PartialEq, Default)]
pub struct Token(pub u32);
#[derive(Clone, Copy, Debug, Eq, PartialEq, Default)]
pub struct Event {
    pub token: Token,
    pub flags: u32,
}
pub struct Bpoll(Fd);
impl Fd {
    pub fn number(self) -> u64 {
        self.0
    }
    pub fn event(initial: u64) -> Result<Self> {
        invoke(Selector::FD_CREATE, 2, initial, 0).map(Self)
    }
    pub fn timer(deadline: u64) -> Result<Self> {
        invoke(Selector::FD_CREATE, 3, deadline, 0).map(Self)
    }
    pub fn ipc(peer: u64) -> Result<Self> {
        invoke(Selector::FD_CREATE, 4, peer, 0).map(Self)
    }
    pub fn signals(mask: u64) -> Result<Self> {
        invoke(Selector::FD_CREATE, 5, mask, 0).map(Self)
    }
    pub fn interrupt(line: Interrupt) -> Result<Self> {
        invoke(Selector::FD_CREATE, 6, line as u64, 0).map(Self)
    }
    pub fn pipe() -> Result<(Self, Self)> {
        let r = invoke(Selector::FD_CREATE, 7, 0, 0)?;
        Ok((Self(r), Self(invoke(Selector::PIPE_PEER, r, 0, 0)?)))
    }
    pub fn bare(cpu: u64) -> Result<Self> {
        invoke(Selector::FD_CREATE, 8, cpu, 0).map(Self)
    }
    /// Descriptor of the boot shell bridge, for the PID 0 supervisor. `READABLE` means
    /// a shell request or a child exit. The shell can withdraw its request after the event, so
    /// take it with [`bootctl::next_until(0)`](super::bootctl::next_until).
    pub fn console() -> Result<Self> {
        invoke(Selector::FD_CREATE, 11, 0, 0).map(Self)
    }
    pub(super) fn tcp(h: u64, id: u64) -> Result<Self> {
        invoke(Selector::FD_CREATE, 10, h, id).map(Self)
    }
    pub(super) fn udp(h: u64, lane: u64) -> Result<Self> {
        invoke(Selector::FD_CREATE, 9, h, lane).map(Self)
    }
    pub fn open(path: &[u8]) -> Result<Self> {
        invoke(
            Selector::FILE_OPEN,
            path.as_ptr() as u64,
            path.len() as u64,
            0,
        )
        .map(Self)
    }
    pub fn read_at(self, offset: u64) -> Result<Option<u8>> {
        Ok(invoke(Selector::FILE_READ, self.0, offset, 0)?
            .try_into()
            .ok())
    }
    pub fn entry(self, index: u64, out: &mut [u8]) -> Result<usize> {
        for (j, b) in out.iter_mut().enumerate() {
            let n = invoke(Selector::FILE_READ, self.0, index, j as u64)?;
            if n == 256 {
                return Ok(j);
            }
            *b = n as u8
        }
        Ok(out.len())
    }
    pub fn read(self) -> Result<u64> {
        invoke(Selector::FD_READ, self.0, 0, 0)
    }
    pub fn write(self, v: u64) -> Result<()> {
        invoke(Selector::FD_WRITE, self.0, v, 0).map(|_| ())
    }
    pub fn close(self) -> Result<()> {
        invoke(Selector::FD_CLOSE, self.0, 0, 0).map(|_| ())
    }
}
impl Bpoll {
    pub fn new() -> Result<Self> {
        invoke(Selector::FD_CREATE, 1, 0, 0).map(|v| Self(Fd(v)))
    }
    pub fn fd(&self) -> Fd {
        self.0
    }
    pub fn register(&self, fd: Fd, token: Token, mask: u32) -> Result<()> {
        invoke(
            Selector::POLL_ADD,
            self.0.0,
            fd.0,
            (token.0 as u64) << 32 | mask as u64,
        )
        .map(|_| ())
    }
    pub fn modify(&self, fd: Fd, token: Token, mask: u32) -> Result<()> {
        invoke(
            Selector::POLL_MOD,
            self.0.0,
            fd.0,
            (token.0 as u64) << 32 | mask as u64,
        )
        .map(|_| ())
    }
    pub fn unregister(&self, fd: Fd) -> Result<()> {
        invoke(Selector::POLL_DEL, self.0.0, fd.0, 0).map(|_| ())
    }
    pub fn wait(&self, events: &mut [Event], deadline: u64) -> Result<usize> {
        let n = invoke(
            Selector::POLL_WAIT,
            self.0.0,
            deadline,
            events.len().min(CAPACITY) as u64,
        )? as usize;
        for (j, e) in events[..n].iter_mut().enumerate() {
            let v = invoke(Selector::POLL_EVENT, j as u64, 0, 0)?;
            *e = Event {
                token: Token((v >> 32) as u32),
                flags: v as u32,
            }
        }
        Ok(n)
    }
    pub fn close(self) -> Result<()> {
        self.0.close()
    }
}
