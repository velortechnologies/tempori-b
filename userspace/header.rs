//! Single-client v1. One outstanding request per peer. Reopen with a fresh
//! driver process after a timeout; never treat a stale reply as a new one.
use super::Selector;
use super::{
    caps::invoke,
    dynamic::{recv, send},
    process::{Pid, now},
};
#[repr(u64)]
#[derive(Clone, Copy)]
pub enum Device {
    Gpio = 0,
    I2c1 = 1,
    Genet = 2,
    Wifi = 3,
}
pub fn grant(pid: Pid, d: Device) -> Result<(), u64> {
    invoke(Selector::HEADER_GRANT, pid, d as u64, 0).map(|_| ())
}
#[repr(u8)]
#[derive(Clone, Copy)]
pub enum Pull {
    Off,
    Up,
    Down,
}
struct Peer(Pid, bool);
impl Peer {
    fn rpc(&mut self, req: u64) -> Result<u64, u64> {
        if self.1 {
            return Err(2);
        }
        send(self.0, req)?;
        self.1 = true;
        let reply = recv(self.0, now().saturating_add(100_000_000))?;
        self.1 = false;
        if reply >> 56 != 0 {
            Err(reply >> 56)
        } else {
            Ok(reply)
        }
    }
}
pub struct Gpio(Peer);
impl Gpio {
    pub fn open(path: &str) -> Result<Self, u64> {
        if path != "/bird/dev/gpio0" {
            return Err(3);
        }
        send(0, super::devfs::OPEN | 16)?;
        let p = recv(0, now() + 500_000_000)?;
        if p == 0 || p == u64::MAX {
            return Err(3);
        }
        Ok(Self::new(p))
    }
    pub fn arm_edge(&mut self, pin: u8, rise: bool, fall: bool) -> Result<(), u64> {
        self.0
            .rpc(3 | (pin as u64) << 8 | (rise as u64) << 16 | (fall as u64) << 17)
            .map(|_| ())
    }
    pub fn wait_edge(&mut self, pin: u8) -> Result<(), u64> {
        if self.0.rpc(4 | (pin as u64) << 8)? == 1 {
            Ok(())
        } else {
            Err(11)
        }
    }

    pub fn new(pid: Pid) -> Self {
        Self(Peer(pid, false))
    }
    pub fn input(&mut self, pin: u8, pull: Pull) -> Result<(), u64> {
        self.0
            .rpc(1 | (pin as u64) << 8 | (pull as u64) << 16)
            .map(|_| ())
    }
    pub fn read(&mut self, pin: u8) -> Result<bool, u64> {
        self.0.rpc((pin as u64) << 8).map(|v| v != 0)
    }
    pub fn output(&mut self, pin: u8, high: bool) -> Result<(), u64> {
        self.0
            .rpc(2 | (pin as u64) << 8 | (high as u64) << 16)
            .map(|_| ())
    }
}
pub struct I2c(Peer);
impl I2c {
    /// Open a registered device from a scheduled, authorized client.
    pub fn open(path: &str) -> Result<Self, u64> {
        let id = super::devfs::instance(path).ok_or(3u64)?;
        send(0, super::devfs::OPEN | id as u64)?;
        let pid = recv(0, now() + 500_000_000)?;
        if pid == u64::MAX || pid == 0 {
            return Err(3);
        }
        Ok(Self::new(pid))
    }
    pub fn new(pid: Pid) -> Self {
        Self(Peer(pid, false))
    }
    fn transfer(&mut self, addr: u8, tx: &[u8], rx: &mut [u8]) -> Result<(), u64> {
        if !(8..=119).contains(&addr)
            || tx.len() > 6
            || rx.len() > 7
            || tx.is_empty() && rx.is_empty()
        {
            return Err(3);
        }
        let mut buf = [0; 8];
        buf[0] = addr;
        buf[1] = tx.len() as u8 | (rx.len() as u8) << 4;
        buf[2..2 + tx.len()].copy_from_slice(tx);
        let reply = self.0.rpc(u64::from_le_bytes(buf))?;
        rx.copy_from_slice(&reply.to_le_bytes()[..rx.len()]);
        Ok(())
    }
    pub fn read(&mut self, addr: u8, rx: &mut [u8]) -> Result<(), u64> {
        self.transfer(addr, &[], rx)
    }
    pub fn write(&mut self, addr: u8, tx: &[u8]) -> Result<(), u64> {
        self.transfer(addr, tx, &mut [])
    }
    /// Combined transaction (repeated START) on Pi 4.
    pub fn read_reg(&mut self, addr: u8, reg: u8, rx: &mut [u8]) -> Result<(), u64> {
        if rx.is_empty() {
            return Err(3);
        }
        self.transfer(addr, &[reg], rx)
    }
}
pub mod controller {
    use super::*;
    /// BSC registers.
    pub const CONTROL: u64 = 0;
    pub const STATUS: u64 = 4;
    pub const LENGTH: u64 = 8;
    pub const ADDRESS: u64 = 12;
    pub const FIFO: u64 = 16;
    /// Commands of [`line`]: unmask the interrupt line, mask it, read the SDA and SCL levels.
    pub const ARM: u64 = 0x104;
    pub const DISARM: u64 = 0x108;
    pub const LEVELS: u64 = 0x10c;
    pub fn gpio(pin: u64, mode: u64, value: u64) -> Result<u64, u64> {
        invoke(Selector::HEADER_GPIO, pin, mode, value)
    }
    pub fn line(off: u64) -> Result<u64, u64> {
        invoke(Selector::HEADER_I2C, 0, off, 0)
    }
    pub fn bsc_init() -> Result<(), u64> {
        invoke(Selector::HEADER_I2C, 0, 256, 0).map(|_| ())
    }
    pub fn read(off: u64) -> Result<u64, u64> {
        invoke(Selector::HEADER_I2C, 0, off, 0)
    }
    pub fn write(off: u64, v: u64) -> Result<(), u64> {
        invoke(Selector::HEADER_I2C, 1, off, v).map(|_| ())
    }
    pub fn serve(f: fn(u64) -> Result<u64, u64>) -> ! {
        while let Ok(req) = recv(0, u64::MAX) {
            let v = f(req).unwrap_or_else(|e| e.clamp(1, 255) << 56);
            if send(0, v).is_err() {
                break;
            }
        }
        super::super::exit(0)
    }
}
/// BCM2711 GENET v5: private DMA buffers, no caller-supplied bus addresses.
pub mod genet {
    use super::{Selector, invoke};
    pub fn read(o: u64) -> Result<u64, u64> {
        invoke(Selector::HEADER_GENET, 0, o, 0)
    }
    pub fn write(o: u64, v: u64) -> Result<u64, u64> {
        invoke(Selector::HEADER_GENET, 1, o, v)
    }
    pub fn setup() -> Result<u64, u64> {
        invoke(Selector::HEADER_GENET, 2, 0, 0)
    }
    pub fn arm() -> Result<u64, u64> {
        invoke(Selector::HEADER_GENET, 3, 0, 0)
    }
    pub fn receive(frame: &mut [u8; 1514]) -> Result<usize, u64> {
        invoke(Selector::HEADER_GENET, 4, frame.as_mut_ptr() as u64, 0).map(|n| n as usize)
    }
    pub fn send(frame: &[u8]) -> Result<u64, u64> {
        invoke(
            Selector::HEADER_GENET,
            5,
            frame.as_ptr() as u64,
            frame.len() as u64,
        )
    }
}

pub mod sdio {
    use super::{Selector, invoke};
    pub fn read(off: u64) -> Result<u32, u64> {
        invoke(Selector::HEADER_SDIO, 0, off, 0).map(|v| v as u32)
    }
    pub fn write(off: u64, v: u32) -> Result<(), u64> {
        invoke(Selector::HEADER_SDIO, 1, off, v.into()).map(|_| ())
    }
    pub fn power(on: bool) -> Result<(), u64> {
        invoke(Selector::HEADER_SDIO, 2, 0, on as u64).map(|_| ())
    }
    pub fn pins() -> Result<(), u64> {
        invoke(Selector::HEADER_SDIO, 2, 1, 0).map(|_| ())
    }
}
