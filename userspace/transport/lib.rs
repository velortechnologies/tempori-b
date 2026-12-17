#![no_std]
//! A fixed-storage active TCP endpoint. Bird owns Ethernet, ARP and routing.
pub mod dns;
pub use smoltcp::socket::tcp::State as TcpState;
use smoltcp::{
    iface::{Config, Interface, SocketHandle, SocketSet, SocketStorage},
    phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken},
    socket::tcp::{Socket, SocketBuffer, State},
    time::{Duration, Instant},
    wire::{HardwareAddress, IpAddress, IpCidr},
};
type Ip = [u8; 4];
fn addr(ip: Ip) -> IpAddress {
    IpAddress::Ipv4(ip.into())
}
struct Port<'a> {
    rx: Option<&'a [u8]>,
    tx: &'a mut [u8],
    len: usize,
}
struct Rx<'a>(&'a [u8]);
struct Tx<'a>(&'a mut [u8], &'a mut usize);
impl RxToken for Rx<'_> {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(self.0)
    }
}
impl TxToken for Tx<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, n: usize, f: F) -> R {
        *self.1 = n;
        f(&mut self.0[..n])
    }
}
impl Device for Port<'_> {
    type RxToken<'a>
        = Rx<'a>
    where
        Self: 'a;
    type TxToken<'a>
        = Tx<'a>
    where
        Self: 'a;
    fn receive(&mut self, _: Instant) -> Option<(Rx<'_>, Tx<'_>)> {
        if self.len != 0 {
            return None;
        }
        Some((Rx(self.rx.take()?), Tx(self.tx, &mut self.len)))
    }
    fn transmit(&mut self, _: Instant) -> Option<Tx<'_>> {
        (self.len == 0).then_some(Tx(self.tx, &mut self.len))
    }
    fn capabilities(&self) -> DeviceCapabilities {
        let mut c = DeviceCapabilities::default();
        c.medium = Medium::Ip;
        c.max_transmission_unit = 1500;
        c
    }
}
pub struct Storage<'a> {
    rx: [u8; 2048],
    tx: [u8; 1024],
    slots: [SocketStorage<'a>; 1],
}
impl Default for Storage<'_> {
    fn default() -> Self {
        Self {
            rx: [0; 2048],
            tx: [0; 1024],
            slots: [SocketStorage::EMPTY],
        }
    }
}
pub struct Tcp<'a> {
    iface: Interface,
    set: SocketSet<'a>,
    handle: SocketHandle,
}
fn stamp(ns: u64) -> Instant {
    Instant::from_micros((ns / 1000) as i64)
}
impl<'a> Tcp<'a> {
    pub fn new(storage: &'a mut Storage<'a>, seed: u64) -> Self {
        let mut cfg = Config::new(HardwareAddress::Ip);
        cfg.random_seed = seed;
        let iface = Interface::new(
            cfg,
            &mut Port {
                rx: None,
                tx: &mut [],
                len: 0,
            },
            stamp(seed),
        );
        let mut set = SocketSet::new(&mut storage.slots[..]);
        let mut socket = Socket::new(
            SocketBuffer::new(&mut storage.rx[..]),
            SocketBuffer::new(&mut storage.tx[..]),
        );
        socket.set_timeout(Some(Duration::from_secs(5)));
        socket.set_ack_delay(None);
        let handle = set.add(socket);
        Self { iface, set, handle }
    }
    pub fn listen(&mut self, local: Ip, port: u16) -> Result<(), u64> {
        self.iface.update_ip_addrs(|ips| {
            ips.clear();
            let _ = ips.push(IpCidr::new(addr(local), 0));
        });
        self.socket().abort();
        self.socket().listen((addr(local), port)).map_err(|_| 3u64)
    }
    pub fn connect(&mut self, local: Ip, src: u16, peer: Ip, port: u16) -> Result<(), u64> {
        self.iface.update_ip_addrs(|ips| {
            ips.clear();
            let _ = ips.push(IpCidr::new(addr(local), 0));
        });
        let s = self.set.get_mut::<Socket>(self.handle);
        s.abort();
        s.connect(self.iface.context(), (addr(peer), port), (addr(local), src))
            .map_err(|_| 3u64)
    }
    pub fn socket(&mut self) -> &mut Socket<'a> {
        self.set.get_mut::<Socket>(self.handle)
    }
    pub fn closed(&mut self) -> bool {
        self.socket().state() == State::Closed
    }
    /// Consume at most one IP packet and emit at most one. Call again for queued output.
    pub fn poll(&mut self, now: u64, rx: Option<&[u8]>, tx: &mut [u8; 1500]) -> usize {
        let mut port = Port { rx, tx, len: 0 };
        self.iface.poll(stamp(now), &mut port, &mut self.set);
        port.len
    }
}
