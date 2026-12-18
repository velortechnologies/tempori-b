//! One serialized request lane per trusted, single-threaded network client.
//! The grant is shared with UDP, not its TX slot. All offsets are in page zero.
use super::Selector;
use super::{
    bpoll::{Bpoll, Event, Fd, Token},
    caps::invoke,
    dynamic::{recv, send},
    process::{Pid, now, signal, wait_signal},
    shm::{Access, Handle},
    socket::Endpoint,
};
use core::sync::atomic::{AtomicU8, AtomicU64, Ordering::*};
type Res<T> = Result<T, u64>;
pub const SLOTS: usize = 8;
pub const CHUNK: usize = 1024;
pub const TAG: u64 = 1 << 63;
pub const BIND: u8 = 1;
pub const LISTEN: u8 = 2;
pub const ACCEPT: u8 = 3;
pub const CONNECT: u8 = 4;
pub const SEND: u8 = 5;
pub const RECV: u8 = 6;
pub const FIN: u8 = 7;
pub const CLOSE: u8 = 8;
pub const PEER: u8 = 9;
pub const LOCAL: u8 = 10;
pub fn pack((ip, p): Endpoint) -> u64 {
    (u32::from_be_bytes(ip) as u64) << 16 | p as u64
}
fn unpack(n: u64) -> Endpoint {
    (((n >> 16) as u32).to_be_bytes(), n as u16)
}
#[derive(Clone, Copy)]
pub struct Lane(pub(crate) *mut u8);
impl Lane {
    fn word(self, k: usize) -> &'static AtomicU64 {
        unsafe { &*self.0.add(2048 + k * 8).cast() }
    }
    pub fn arg(self) -> u64 {
        self.word(0).load(Acquire)
    }
    pub fn copy_in(self, out: &mut [u8]) {
        for (i, b) in out.iter_mut().take(CHUNK).enumerate() {
            *b = unsafe { &*self.0.add(2304 + i).cast::<AtomicU8>() }.load(Relaxed)
        }
    }
    pub fn copy_out(self, data: &[u8]) {
        for (i, &b) in data.iter().take(CHUNK).enumerate() {
            unsafe { &*self.0.add(2304 + i).cast::<AtomicU8>() }.store(b, Relaxed)
        }
    }
    pub fn publish(self, idx: usize, state: u64, pid: Pid) {
        if idx < SLOTS && self.word(8 + idx).swap(state, AcqRel) != state {
            let _ = invoke(Selector::PEER_NOTIFY, pid, 0, 0);
        }
    }
    pub fn reply(self, pid: Pid, v: Res<u64>) {
        self.word(1)
            .store(v.unwrap_or_else(u64::wrapping_neg), Release);
        let _ = signal(pid, 32);
    }
}
#[derive(Clone, Copy)]
pub struct TcpClient {
    pub(crate) stack: Pid,
    pub(crate) h: u64,
    pub(crate) lane: Lane,
}
impl TcpClient {
    /// # Safety
    /// As with UDP, attach once, serialize calls and keep the trusted mapping alive.
    pub unsafe fn attach(stack: Pid, deadline: u64) -> Res<Self> {
        let h = Handle::from_token(recv(stack, deadline)?)?;
        if h.pages()? != 129 {
            return Err(8);
        }
        Ok(Self {
            stack,
            h: h.token(),
            lane: Lane(h.map(Access::ReadWrite)?),
        })
    }
    fn rpc(&self, op: u8, id: u64, arg: u64) -> Res<u64> {
        if self.lane.word(2).load(Acquire) != 0 {
            return Err(7);
        }
        self.lane.word(0).store(arg, Release);
        send(self.stack, TAG | (id << 8) | op as u64)?;
        signal(self.stack, 8)?;
        if let Err(e) = wait_signal(32, now() + 1_000_000_000) {
            self.lane.word(2).store(1, Release);
            return Err(e);
        }
        let n = self.lane.word(1).load(Acquire);
        if n >> 63 != 0 {
            Err(n.wrapping_neg())
        } else {
            Ok(n)
        }
    }
    fn adopt(self, id: u64) -> Res<TcpSocket> {
        match Fd::tcp(self.h, id) {
            Ok(fd) => Ok(TcpSocket {
                client: self,
                id,
                fd,
            }),
            Err(e) => {
                let _ = self.rpc(CLOSE, id, 0);
                Err(e)
            }
        }
    }
    pub fn bind(self, addr: Endpoint) -> Res<TcpSocket> {
        self.adopt(self.rpc(BIND, 0, pack(addr))?)
    }
}
pub struct TcpSocket {
    client: TcpClient,
    id: u64,
    fd: Fd,
}
impl TcpSocket {
    fn op(&self, op: u8, arg: u64) -> Res<u64> {
        self.client.rpc(op, self.id, arg)
    }
    pub fn fd(&self) -> Fd {
        self.fd
    }
    pub fn local_addr(&self) -> Res<Endpoint> {
        self.op(LOCAL, 0).map(unpack)
    }
    pub fn peer_addr(&self) -> Res<Endpoint> {
        self.op(PEER, 0).map(unpack)
    }
    pub fn listen(&self) -> Res<()> {
        self.op(LISTEN, 0).map(|_| ())
    }
    pub fn accept(&self) -> Res<Self> {
        self.client.adopt(self.op(ACCEPT, 0)?)
    }
    /// Initiate asynchronously. Wait for WRITABLE or ERROR before sending.
    pub fn connect(&self, peer: Endpoint) -> Res<()> {
        self.op(CONNECT, pack(peer)).map(|_| ())
    }
    pub fn send(&self, data: &[u8]) -> Res<usize> {
        if data.is_empty() {
            return Ok(0);
        }
        self.client.lane.copy_out(data);
        self.op(SEND, data.len().min(CHUNK) as u64)
            .map(|v| v as usize)
    }
    pub fn recv(&self, data: &mut [u8]) -> Res<usize> {
        if data.is_empty() {
            return Ok(0);
        }
        let n = self.op(RECV, data.len().min(CHUNK) as u64)? as usize;
        self.client.lane.copy_in(data.get_mut(..n).ok_or(3u64)?);
        Ok(n)
    }
    pub fn poll(&self, mask: u32, deadline: u64) -> Res<u32> {
        let p = Bpoll::new()?;
        let mut ev = [Event::default()];
        let result = p
            .register(self.fd, Token(0), mask)
            .and_then(|_| p.wait(&mut ev, deadline))
            .map(|n| if n == 0 { 0 } else { ev[0].flags });
        p.close()?;
        result
    }
    pub fn shutdown(&self) -> Res<()> {
        self.op(FIN, 0).map(|_| ())
    }
    pub fn close(self) -> Res<()> {
        let r = self.op(CLOSE, 0);
        self.fd.close()?;
        r.map(|_| ())
    }
}
