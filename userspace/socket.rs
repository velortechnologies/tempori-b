//! Single-producer / single-consumer UDP endpoint. One shared TX lane, separate RX slots per binding.
#[cfg(not(test))]
use super::Selector;
#[cfg(not(test))]
use super::{
    dynamic::{recv, send},
    process::Pid,
    shm::{Access, Handle, create},
};
use core::sync::atomic::{AtomicU8, AtomicU64, Ordering::*};
/// Bind requests are 16-bit ports; the next bit selects explicit release.
pub const UNBIND: u64 = 1 << 16;
pub const MAX: usize = 1472;
#[cfg(pi_lab)]
pub const HOST: [u8; 4] = [198, 18, 0, 2];
#[cfg(not(pi_lab))]
pub const HOST: [u8; 4] = [10, 0, 2, 2];
pub const PORT: u16 = 7026; // example port, not a binding constraint
pub fn on_link(local: [u8; 4], dst: [u8; 4]) -> bool {
    local[0] != 0 && local[..3] == dst[..3] && dst != local && !matches!(dst[3], 0 | 255)
}
fn allowed(port: u16) -> bool {
    !matches!(port, 0 | 67 | 68 | 7007)
}
// Spare words in the first half-page, outside the TX payload.
impl Slot {
    fn config(&self, offset: usize) -> &AtomicU64 {
        unsafe { &*self.0.add(1536 + offset * 8).cast() }
    }
    fn local(&self) -> [u8; 4] {
        (self.config(0).load(Acquire) as u32).to_be_bytes()
    }
    fn port(&self) -> u16 {
        self.config(1).load(Acquire) as u16
    }
    fn bind(&self, port: u16) -> Result<(), u64> {
        if !allowed(port) {
            return Err(8);
        }
        self.config(1)
            .compare_exchange(0, port as u64, AcqRel, Acquire)
            .map(|_| ())
            .map_err(|_| 2)
    }
}
pub type Endpoint = ([u8; 4], u16);
struct Slot(*mut u8);
impl Slot {
    fn state(&self) -> &AtomicU64 {
        unsafe { &*self.0.cast() }
    }
    fn byte(&self, i: usize) -> &AtomicU8 {
        unsafe { &*self.0.add(i + 8).cast() }
    }
    fn put(&mut self, data: &[u8], (ip, port): Endpoint) -> Result<usize, u64> {
        if data.len() > MAX || port == 0 || ip[0] == 0 || ip[0] >= 224 {
            return Err(3);
        }
        if self.state().load(Acquire) != 0 {
            return Err(2);
        }
        for (i, &v) in data.iter().enumerate() {
            self.byte(i).store(v, Relaxed)
        }
        self.state().store(
            ((u32::from_be_bytes(ip) as u64) << 32) | (port as u64) << 16 | data.len() as u64,
            Release,
        );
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
        let ip = ((meta >> 32) as u32).to_be_bytes();
        let result = if ip[0] == 0 || ip[0] >= 224 || n > MAX || n > out.len() || port == 0 {
            Err(3)
        } else {
            for (i, b) in out[..n].iter_mut().enumerate() {
                *b = self.byte(i).load(Relaxed)
            }
            Ok((n, (ip, port)))
        };
        self.state().store(0, Release);
        result
    }
}
pub const SOCKETS: usize = 64;
pub const RX_DEPTH: usize = 4;
const PAGES: usize = 1 + SOCKETS * RX_DEPTH / 2;
struct Ring(Slot);
impl core::ops::Deref for Ring {
    type Target = Slot;
    fn deref(&self) -> &Slot {
        &self.0
    }
}
impl Ring {
    // Each cursor has one writer. Slot state publishes data and releases capacity.
    fn at(&self, n: u64) -> Slot {
        Slot(unsafe { self.0.0.add(n as usize % RX_DEPTH * 2048) })
    }
    fn ready(&self) -> bool {
        self.at(self.config(2).load(Relaxed)).state().load(Acquire) != 0
    }
    fn put(&mut self, data: &[u8], src: Endpoint) -> Result<usize, u64> {
        let n = self.config(3).load(Relaxed);
        let len = self.at(n).put(data, src)?;
        self.config(3).store(n.wrapping_add(1), Relaxed);
        Ok(len)
    }
    fn take(&mut self, out: &mut [u8]) -> Result<(usize, Endpoint), u64> {
        let n = self.config(2).load(Relaxed);
        let result = self.at(n).take(out);
        if result != Err(2) {
            self.config(2).store(n.wrapping_add(1), Relaxed);
        }
        result
    }
}
impl Slot {
    fn lane(&self, i: usize) -> Ring {
        assert!(i < SOCKETS);
        Ring(Slot(unsafe { self.0.add(4096 + i * RX_DEPTH * 2048) }))
    }
    fn find(&self, p: u16) -> Option<Ring> {
        (0..SOCKETS).map(|i| self.lane(i)).find(|x| x.port() == p)
    }
    // Called only by the stack after checking the caller's port table.
    fn release(&self, port: u16) -> bool {
        if !allowed(port) || (self.state().load(Acquire) != 0 && self.port() == port) {
            return false;
        }
        let Some(rx) = self.find(port) else {
            return false;
        };
        for n in 0..RX_DEPTH {
            rx.at(n as u64).state().store(0, Release);
        }
        rx.config(2).store(0, Relaxed);
        rx.config(3).store(0, Relaxed);
        rx.config(0).store(0, Release);
        rx.config(1).store(0, Release);
        true
    }
    fn reserve(&self, mut port: u16) -> Result<Ring, u64> {
        if port == 0 {
            port = (49152..=49216)
                .find(|&p| self.find(p).is_none())
                .ok_or(2u64)?;
        }
        if !allowed(port) {
            return Err(8);
        }
        if self.find(port).is_some() {
            return Err(2);
        }
        let lane = self.find(0).ok_or(2u64)?;
        lane.config(4).fetch_add(1, AcqRel);
        lane.bind(port)?;
        Ok(lane)
    }
}
#[cfg(not(test))]
pub struct UdpSocket {
    handle: u64,
    stack: Pid,
    tx: Slot,
    rx: Ring,
    port: u16,
}
#[cfg(not(test))]
impl UdpSocket {
    pub fn tcp(&self) -> super::tcp::TcpClient {
        super::tcp::TcpClient {
            stack: self.stack,
            h: self.handle,
            lane: super::tcp::Lane(self.tx.0),
        }
    }
    pub fn fd(&self) -> Result<super::bpoll::Fd, u64> {
        if self.port == 0 {
            return Err(8);
        }
        let index = (self.rx.0.0 as usize - self.tx.0 as usize - 4096) / 8192;
        super::bpoll::Fd::udp(
            self.handle,
            (self.rx.config(4).load(Acquire) << 6) | index as u64,
        )
    }
    fn claim(stack: Pid, tx: &Slot, p: u16, deadline: u64) -> Result<Ring, u64> {
        if p != 0 && !allowed(p) {
            return Err(8);
        }
        send(stack, p as u64)?;
        super::process::signal(stack, 8)?;
        super::process::wait_signal(8, deadline)?;
        let port = tx.config(4).load(Acquire) as u16;
        if port == 0 {
            return Err(2);
        }
        tx.reserve(port)
    }

    /// # Safety
    /// Trusted stack must keep the mapping live. One single-threaded client;
    /// call bind once, then bind_more. Explicitly close bindings or let process exit reclaim them.
    pub unsafe fn bind(stack: Pid, port: u16, deadline: u64) -> Result<Self, u64> {
        if port != 0 && !allowed(port) {
            return Err(8);
        }
        let h = Handle::from_token(recv(stack, deadline)?)?;
        if h.pages()? != PAGES {
            return Err(8);
        }
        let tx = Slot(h.map(Access::ReadWrite)?);
        let rx = Self::claim(stack, &tx, port, deadline)?;
        Ok(Self {
            handle: h.token(),
            stack,
            tx,
            port: rx.port(),
            rx,
        })
    }
    pub fn bind_more(&mut self, port: u16) -> Result<Self, u64> {
        let rx = Self::claim(self.stack, &self.tx, port, u64::MAX)?;
        Ok(Self {
            handle: self.handle,
            stack: self.stack,
            tx: Slot(self.tx.0),
            port: rx.port(),
            rx,
        })
    }
    /// Release one binding, dropping unread RX. Busy while its TX is pending.
    /// The closed handle can still call bind_more on the same client mapping.
    pub fn close(&mut self) -> Result<(), u64> {
        if self.port == 0 {
            return Err(8);
        }
        send(self.stack, UNBIND | u64::from(self.port))?;
        // Never allow this handle to access a reused lane after an ambiguous error.
        let port = core::mem::take(&mut self.port);
        super::process::signal(self.stack, 8)?;
        super::process::wait_signal(8, u64::MAX)?;
        if self.tx.config(4).load(Acquire) != u64::from(port) {
            self.port = port;
            return Err(2);
        }
        Ok(())
    }
    pub fn bound(&self) -> [u8; 4] {
        if self.port == 0 {
            return [0; 4];
        }
        self.rx.local()
    }
    pub fn bind_addr(&mut self, ip: [u8; 4]) -> Result<(), u64> {
        if self.port == 0 {
            return Err(8);
        }
        if ip != [0; 4]
            && ip != self.tx.local()
            && u32::from_be_bytes(ip) as u64 != self.tx.config(3).load(Acquire)
        {
            return Err(8);
        }
        self.rx
            .config(0)
            .store(u32::from_be_bytes(ip) as u64, Release);
        Ok(())
    }
    pub fn local_port(&self) -> u16 {
        self.port
    }
    pub fn try_recv_from(&mut self, out: &mut [u8]) -> Result<(usize, Endpoint), u64> {
        if self.port == 0 {
            return Err(8);
        }
        self.rx.take(out)
    }
    /// Wait for any readable socket from one stack. Returns slice index.
    pub fn poll(set: &[&Self], deadline: u64) -> Result<usize, u64> {
        let first = set.first().ok_or(3u64)?;
        if set.iter().any(|s| s.port == 0) {
            return Err(8);
        }
        if set.iter().any(|s| s.tx.0 != first.tx.0) {
            return Err(3);
        }
        loop {
            if let Some(i) = set.iter().position(|s| s.rx.ready()) {
                return Ok(i);
            }
            if recv(first.stack, deadline)? != 1 {
                return Err(3);
            }
        }
    }
    /// Success means queued, not delivered. 2 busy, 3 invalid, 8 off-link.
    pub fn send_to(&mut self, data: &[u8], to: Endpoint) -> Result<usize, u64> {
        if self.port == 0 {
            return Err(8);
        }
        if self.tx.local()[0] == 0 || !matches!(to.0[0],1..=126|128..=223) {
            return Err(8);
        }
        if self.tx.state().load(Acquire) != 0 {
            return Err(2);
        }
        self.tx.config(1).store(self.port as u64, Relaxed);
        self.tx
            .config(2)
            .store(u32::from_be_bytes(self.bound()) as u64, Release);
        let n = self.tx.put(data, to)?;
        super::process::signal(self.stack, 4)?;
        Ok(n)
    }
    /// Absolute monotonic ns. Too-small buffer consumes the datagram.
    pub fn recv_from(&mut self, out: &mut [u8], deadline: u64) -> Result<(usize, Endpoint), u64> {
        Self::poll(&[self], deadline)?;
        if self.port == 0 {
            return Err(8);
        }
        self.rx.take(out)
    }
}
#[cfg(not(test))]
pub struct Server {
    page: Handle,
    app: Pid,
    tx: Slot,
}
#[cfg(not(test))]
impl Server {
    pub fn tcp_lane(&self) -> super::tcp::Lane {
        super::tcp::Lane(self.tx.0)
    }
    pub fn alive(&self) -> bool {
        super::caps::invoke(Selector::PEER_ALIVE, self.app, 0, 0).is_ok()
    }
    pub fn close(self) -> Result<(), u64> {
        self.page.close()
    }
    pub fn release_port(&self, port: u16) -> bool {
        self.tx.release(port)
    }
    pub fn ack(&self, p: u16) {
        self.tx.config(4).store(p as u64, Release);
        let _ = super::process::signal(self.app, 8);
    }

    pub fn grant(app: Pid, ip: [u8; 4]) -> Result<Self, u64> {
        let page = create(PAGES)?;
        let base = page.map(Access::ReadWrite)?;
        Slot(base)
            .config(0)
            .store(u32::from_be_bytes(ip) as u64, Release);
        page.send_to(app, Access::ReadWrite)?;
        Ok(Self {
            page,
            app,
            tx: Slot(base),
        })
    }
    pub fn secondary(&self, ip: [u8; 4]) {
        self.tx
            .config(3)
            .store(u32::from_be_bytes(ip) as u64, Release)
    }
    pub fn source(&self) -> [u8; 4] {
        (self.tx.config(2).load(Acquire) as u32).to_be_bytes()
    }
    pub fn owner(&self, p: u16) -> Option<[u8; 4]> {
        self.tx.find(p).map(|s| s.local())
    }
    pub fn configure(&self, ip: [u8; 4]) {
        self.tx
            .config(0)
            .store(u32::from_be_bytes(ip) as u64, Release)
    }
    pub fn port(&self) -> Option<u16> {
        let p = self.tx.port();
        (allowed(p) && self.tx.find(p).is_some()).then_some(p)
    }
    pub fn destination(&self) -> Option<[u8; 4]> {
        let v = self.tx.state().load(Acquire);
        (v != 0).then_some(((v >> 32) as u32).to_be_bytes())
    }
    fn notify(&self) {
        let _ = super::caps::invoke(Selector::PEER_NOTIFY, self.app, 0, 0);
    }
    pub fn discard(&mut self) {
        self.tx.state().store(0, Release);
        self.notify();
    }
    pub fn deliver(&mut self, dst: u16, src: Endpoint, data: &[u8]) -> Result<(), u64> {
        if !allowed(dst) {
            return Err(8);
        }
        self.tx.find(dst).ok_or(8u64)?.put(data, src)?;
        match send(self.app, 1) {
            Ok(_) => Ok(()),
            Err(2) => {
                self.notify();
                Ok(())
            }
            Err(e) => Err(e),
        }
    }
    pub fn outgoing(&mut self, out: &mut [u8]) -> Result<(usize, Endpoint), u64> {
        let result = self.tx.take(out);
        if result != Err(2) {
            self.notify()
        }
        result
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_is_scoped_and_resets_receive_state() {
        let mut p = [0u64; PAGES * 512];
        let mut table = Slot(p.as_mut_ptr().cast());
        let mut a = table.reserve(7026).unwrap();
        let mut b = table.reserve(7027).unwrap();
        a.put(b"old", (HOST, 22)).unwrap();
        a.config(0).store(42, Release);
        b.put(b"other", (HOST, 23)).unwrap();
        table.config(1).store(7027, Release);
        table.put(b"pending", (HOST, 24)).unwrap();
        assert!(!table.release(7027));
        assert!(!table.release(0));
        assert!(table.release(7026));
        assert!(!table.release(7026));
        let mut next = table.reserve(7026).unwrap();
        assert_eq!(next.local(), [0; 4]);
        assert_eq!(next.take(&mut [0; 8]), Err(2));
        assert_eq!(b.take(&mut [0; 8]), Ok((5, (HOST, 23))));
        assert_eq!(table.take(&mut [0; 8]), Ok((7, (HOST, 24))));
        assert!(table.release(7027));
    }
    #[test]
    fn bursts() {
        let mut p = [0u64; PAGES * 512];
        let table = Slot(p.as_mut_ptr().cast());
        let mut q = table.reserve(7026).unwrap();
        for _ in 0..10 {
            for i in 0..RX_DEPTH {
                q.put(&[i as u8; MAX], (HOST, 90 + i as u16)).unwrap();
            }
            assert_eq!(q.put(b"full", (HOST, 88)), Err(2));
            assert!(q.ready());
            assert_eq!(q.take(&mut []), Err(3));
            for i in 1..RX_DEPTH {
                let mut out = [0; MAX];
                assert_eq!(q.take(&mut out), Ok((MAX, (HOST, 90 + i as u16))));
                assert_eq!(out, [i as u8; MAX]);
            }
            assert!(!q.ready());
        }
        for _ in 0..RX_DEPTH {
            q.put(&[], (HOST, 10)).unwrap();
        }
        assert!(table.release(7026));
        let q = table.reserve(7026).unwrap();
        for i in 0..RX_DEPTH {
            assert_eq!(q.at(i as u64).state().load(Acquire), 0);
        }
    }
    #[test]
    fn bindings() {
        let mut p = [0u64; PAGES * 512];
        let table = Slot(p.as_mut_ptr().cast());
        let mut a = table.reserve(7026).unwrap();
        assert!(matches!(table.reserve(7026), Err(2)));
        assert!(matches!(table.reserve(68), Err(8)));
        a.put(b"first", (HOST, 22)).unwrap();
        for i in 1..SOCKETS {
            let mut b = table.reserve(0).unwrap();
            assert_eq!(b.port() as usize, 49151 + i);
            b.put(b"b", (HOST, 23)).unwrap();
        }
        assert!(matches!(table.reserve(0), Err(2)));
        assert_eq!(
            table.find(49214).unwrap().take(&mut [0; 2]),
            Ok((1, (HOST, 23)))
        );
        assert_eq!(a.take(&mut [0; 5]), Ok((5, (HOST, 22))));
    }
    #[test]
    fn tuple() {
        let mut p = [0u64; 512];
        let mut s = Slot(p.as_mut_ptr().cast());
        for port in [0, 67, 68, 7007] {
            assert_eq!(s.bind(port), Err(8))
        }
        s.bind(49152).unwrap();
        assert_eq!(s.port(), 49152);
        assert_eq!(s.bind(42), Err(2));
        for ip in [[10, 90, 1, 1], [10, 90, 1, 254]] {
            assert!(on_link([10, 90, 1, 2], ip));
            s.put(b"pi", (ip, 65535)).unwrap();
            assert_eq!(s.take(&mut [0; 2]), Ok((2, (ip, 65535))))
        }
        for ip in [[10, 90, 2, 1], [10, 90, 1, 255], [10, 90, 1, 2]] {
            assert!(!on_link([10, 90, 1, 2], ip))
        }
    }
    #[test]
    fn datagrams() {
        let mut page = [0u64; 512];
        let mut slot = Slot(page.as_mut_ptr().cast());
        for n in [0, 1, 1472] {
            assert_eq!(slot.put(&[7; MAX][..n], (HOST, 42)), Ok(n));
            assert_eq!(slot.put(b"busy", (HOST, 42)), Err(2));
            let mut out = [0; MAX];
            assert_eq!(slot.take(&mut out), Ok((n, (HOST, 42))));
            assert_eq!(out[..n], [7; MAX][..n]);
        }
        assert_eq!(slot.put(&[0; 1473], (HOST, 42)), Err(3));
        slot.put(b"pi", (HOST, 42)).unwrap();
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
