//! Single-producer / single-consumer UDP endpoint. One page, two independent slots.
#[cfg(not(test))]
use super::{
    dynamic::{recv, send},
    process::Pid,
    shm::{Access, Handle, create},
};
use core::sync::atomic::{AtomicU8, AtomicU64, Ordering::*};
pub const MAX: usize = 1472;
#[cfg(pi_lab)]
pub const HOST: [u8; 4] = [198, 18, 0, 2];
#[cfg(not(pi_lab))]
pub const HOST: [u8; 4] = [10, 0, 2, 2];
pub const PORT: u16 = 7026;
pub type Endpoint = ([u8; 4], u16);
struct Slot(*mut u8);
impl Slot {
    fn state(&self) -> &AtomicU64 {
        unsafe { &*self.0.cast() }
    }
    fn byte(&self, i: usize) -> &AtomicU8 {
        unsafe { &*self.0.add(i + 8).cast() }
    }
    fn put(&mut self, data: &[u8], port: u16) -> Result<usize, u64> {
        if data.len() > MAX || port == 0 || port == PORT || port == 7007 {
            return Err(3);
        }
        if self.state().load(Acquire) != 0 {
            return Err(2);
        }
        for (i, &v) in data.iter().enumerate() {
            self.byte(i).store(v, Relaxed)
        }
        self.state()
            .store((port as u64) << 16 | data.len() as u64, Release);
        Ok(data.len())
    }
    fn take(&mut self, out: &mut [u8]) -> Result<(usize, Endpoint), u64> {
        let meta = self.state().load(Acquire);
        if meta == 0 {
            return Err(2);
        }
        let n = (meta & 65535) as usize;
        let port = (meta >> 16) as u16;
        // Never trust a client-supplied size or port, even after SDK validation.
        let result = if meta >> 32 != 0
            || n > MAX
            || n > out.len()
            || port == 0
            || port == PORT
            || port == 7007
        {
            Err(3)
        } else {
            for (i, b) in out[..n].iter_mut().enumerate() {
                *b = self.byte(i).load(Relaxed)
            }
            Ok((n, (HOST, port)))
        };
        self.state().store(0, Release);
        result
    }
}
#[cfg(not(test))]
pub struct UdpSocket {
    stack: Pid,
    tx: Slot,
    rx: Slot,
}
#[cfg(not(test))]
impl UdpSocket {
    /// # Safety
    /// Trusted supervisor-selected stack must keep the mapping live through
    /// socket use. Bind once per process; no concurrent unmap or rebind.
    pub unsafe fn bind(stack: Pid, port: u16, deadline: u64) -> Result<Self, u64> {
        if port != PORT {
            return Err(8);
        }
        let h = Handle::from_token(recv(stack, deadline)?)?;
        if h.pages()? != 1 {
            return Err(8);
        }
        let base = h.map(Access::ReadWrite)?;
        Ok(Self {
            stack,
            tx: Slot(base),
            rx: Slot(unsafe { base.add(2048) }),
        })
    }
    /// Success means queued, not delivered. 2 busy, 3 invalid, 8 off-link.
    pub fn send_to(&mut self, data: &[u8], to: Endpoint) -> Result<usize, u64> {
        if to.0 != HOST {
            return Err(8);
        }
        let n = self.tx.put(data, to.1)?;
        // This lane carries only TX-ready. A pending notification also
        // covers a subsequent publication consumed after the first slot.
        match send(self.stack, 1) {
            Ok(_) | Err(2) => (),
            Err(e) => return Err(e),
        }
        Ok(n)
    }
    /// Absolute monotonic ns. Too-small buffer consumes the datagram.
    pub fn recv_from(&mut self, out: &mut [u8], deadline: u64) -> Result<(usize, Endpoint), u64> {
        if recv(self.stack, deadline)? != 1 {
            return Err(3);
        }
        self.rx.take(out)
    }
}
#[cfg(not(test))]
pub struct Server {
    app: Pid,
    tx: Slot,
    rx: Slot,
}
#[cfg(not(test))]
impl Server {
    pub fn grant(app: Pid) -> Result<Self, u64> {
        let page = create(1)?;
        let base = page.map(Access::ReadWrite)?;
        page.send_to(app, Access::ReadWrite)?;
        Ok(Self {
            app,
            tx: Slot(base),
            rx: Slot(unsafe { base.add(2048) }),
        })
    }
    pub fn deliver(&mut self, src: Endpoint, data: &[u8]) -> Result<(), u64> {
        if src.0 != HOST {
            return Err(8);
        }
        self.rx.put(data, src.1)?;
        send(self.app, 1).map(|_| ())
    }
    pub fn outgoing(&mut self, out: &mut [u8]) -> Result<(usize, Endpoint), u64> {
        self.tx.take(out)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn datagrams() {
        let mut page = [0u64; 512];
        let mut slot = Slot(page.as_mut_ptr().cast());
        for n in [0, 1, 1472] {
            assert_eq!(slot.put(&[7; MAX][..n], 42), Ok(n));
            assert_eq!(slot.put(b"busy", 42), Err(2));
            let mut out = [0; MAX];
            assert_eq!(slot.take(&mut out), Ok((n, (HOST, 42))));
            assert_eq!(out[..n], [7; MAX][..n]);
        }
        assert_eq!(slot.put(&[0; 1473], 42), Err(3));
        slot.put(b"pi", 42).unwrap();
        assert_eq!(slot.take(&mut [0; 1]), Err(3));
        assert_eq!(slot.take(&mut []), Err(2));
    }
    #[test]
    fn hostile_metadata() {
        let mut page = [0u64; 512];
        let mut slot = Slot(page.as_mut_ptr().cast());
        for m in [
            1,
            1 << 32,
            65536 + 1473,
            (PORT as u64) << 16,
            7007 << 16,
            u64::MAX,
        ] {
            slot.state().store(m, Release);
            assert_eq!(slot.take(&mut [0; MAX]), Err(3));
        }
    }
}
