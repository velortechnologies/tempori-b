//! Raspberry Pi header. Mediate shared GPIO words; neither owner gets a whole MMIO page.
//!
//! The Zero 2 W mediates I2C1 only. Its GPIO pulls and edges, network and Wi-Fi need board tests.
use super::*;
#[cfg(board = "rpi4")]
mod genet;
#[cfg(board = "rpi4")]
mod sdio;
pub(crate) static ENABLE: A = A::new(0);
static OWN: [A; 4] = [const { A::new(NONE) }; 4];
const GPIO: usize = kernel::bsp::GPIO_BASE as usize;
const BSC: usize = kernel::bsp::BSC1_BASE as usize;

/// Device of the header lease. The value is its grant number and its index in [`OWN`].
#[derive(Clone, Copy)]
enum Device {
    Gpio = 0,
    I2c1 = 1,
    Genet = 2,
    Wifi = 3,
}
impl Device {
    /// Devices that this board mediates.
    #[cfg(board = "rpi4")]
    const PRESENT: &[Self] = &[Self::Gpio, Self::I2c1, Self::Genet, Self::Wifi];
    #[cfg(board = "rpi_zero2w")]
    const PRESENT: &[Self] = &[Self::I2c1];

    fn granted(number: u64) -> Option<Self> {
        Self::PRESENT.iter().copied().find(|&d| d as u64 == number)
    }
    fn called(op: u64) -> Option<Self> {
        Some(match op {
            super::sysno::HEADER_GPIO => Self::Gpio,
            super::sysno::HEADER_I2C => Self::I2c1,
            super::sysno::HEADER_GENET => Self::Genet,
            super::sysno::HEADER_SDIO => Self::Wifi,
            _ => return None,
        })
    }
    fn owner(self) -> &'static A {
        &OWN[self as usize]
    }
}
fn read(a: usize) -> u32 {
    unsafe {
        let v = (a as *const u32).read_volatile();
        asm!("dmb sy", options(nostack));
        v
    }
}
fn write(a: usize, v: u32) {
    unsafe {
        (a as *mut u32).write_volatile(v);
        asm!("dsb sy", options(nostack));
    }
}
fn field(a: usize, mask: u32, v: u32) {
    write(a, (read(a) & !mask) | (v & mask))
}
fn mode(p: usize, v: u32) {
    let s = 3 * (p % 10);
    field(GPIO + 4 * (p / 10), 7 << s, v << s)
}
#[cfg(board = "rpi4")]
fn pull(p: usize, v: u32) {
    let s = 2 * (p % 16);
    field(GPIO + 0xe4 + 4 * (p / 16), 3 << s, v << s)
}
pub(super) fn cleanup(i: usize) {
    let pid = DIR[i].pid.load(Acquire);
    if pid == NONE {
        return;
    }
    for &device in Device::PRESENT {
        if device.owner().load(Acquire) != pid {
            continue;
        }
        lines::disarm(device);
        match device {
            Device::I2c1 => {
                write(BSC, 0x30);
                write(BSC + 4, 0x302);
                mode(2, 0);
                mode(3, 0)
            }
            #[cfg(board = "rpi4")]
            Device::Gpio => {
                edge(0);
                for p in [17, 27] {
                    mode(p, 0);
                    pull(p, 2)
                }
            }
            #[cfg(board = "rpi4")]
            Device::Genet => genet::stop(),
            #[cfg(board = "rpi4")]
            Device::Wifi => sdio::stop(),
            #[cfg(board = "rpi_zero2w")]
            Device::Gpio | Device::Genet | Device::Wifi => unreachable!(),
        }
        device.owner().store(NONE, Release);
    }
}
pub(super) fn call(i: usize, op: u64, a: u64, b: u64, c: u64) -> Result<u64, u64> {
    if ENABLE.load(Acquire) == 0 || !leader(i) {
        return Err(8);
    }
    if op == super::sysno::HEADER_GRANT {
        if i != 0 {
            return Err(8);
        }
        let _guard = transaction();
        let j = index(a);
        if j == 0
            || !live(a)
            || !leader(j)
            || stopping(j)
            || shm::closed(a)
            || DIR[j].held.load(Acquire) == 0
        {
            return Err(3);
        }
        let device = Device::granted(b).ok_or(3u64)?;
        if OWN.iter().any(|o| o.load(Acquire) == a) {
            return Err(2);
        }
        device
            .owner()
            .compare_exchange(NONE, a, AcqRel, Acquire)
            .map_err(|_| 2u64)?;
        return Ok(0);
    }
    let device = Device::called(op).ok_or(8u64)?;
    if device.owner().load(Acquire) != DIR[i].pid.load(Acquire) {
        return Err(8);
    }
    match device {
        Device::I2c1 => bsc(a, b, c),
        #[cfg(board = "rpi4")]
        Device::Gpio => gpio(a, b, c),
        #[cfg(board = "rpi4")]
        Device::Genet => genet::call(i, a, b, c),
        #[cfg(board = "rpi4")]
        Device::Wifi => sdio::call(a, b, c),
        #[cfg(board = "rpi_zero2w")]
        Device::Gpio | Device::Genet | Device::Wifi => Err(8),
    }
}

/// GPIO 17, 22 and 27.
#[cfg(board = "rpi4")]
fn gpio(a: u64, b: u64, c: u64) -> Result<u64, u64> {
    if !matches!(a, 17 | 22 | 27) {
        return Err(8);
    }
    let p = a as usize;
    match b {
        3 if p == 27 && c <= 3 => {
            lines::disarm(Device::Gpio);
            edge(c);
            if c != 0 {
                lines::arm(Device::Gpio)
            }
        }
        4 if p == 27 => return Ok((read(GPIO + 0x40) & EDGE != 0) as u64),
        0 => return Ok(((read(GPIO + 0x34) >> p) & 1) as u64),
        1 if c <= 2 => {
            mode(p, 0);
            pull(p, c as u32)
        }
        2 if p == 17 && c <= 1 => {
            mode(27, 0);
            write(GPIO + if c == 1 { 0x1c } else { 0x28 }, 1 << p);
            mode(p, 1)
        }
        _ => return Err(8),
    }
    Ok(0)
}

/// BSC1 register window, only DONE/TX interrupts, no DMA.
fn bsc(a: u64, b: u64, c: u64) -> Result<u64, u64> {
    match (a, b) {
        (0, 0x104) => lines::arm(Device::I2c1),
        (0, 0x108) => lines::disarm(Device::I2c1),
        (0, 0x10c) => return Ok(((read(GPIO + 0x34) >> 2) & 3) as u64),
        (1, 0x110) if c < 4 => {
            // Open drain: release to external pullups, never drive a high.
            write(GPIO + 0x28, 12);
            mode(2, (c & 1) as u32);
            mode(3, ((c >> 1) & 1) as u32);
        }
        (0, 0x100) => {
            mode(2, 4);
            mode(3, 4)
        }
        (0, 4 | 0x10) => return Ok(read(BSC + b as usize) as u64),
        (1, 0) if c & !0x83b1 == 0 => write(BSC, c as u32),
        (1, 4) if c & !0x302 == 0 => write(BSC + 4, c as u32),
        (1, 8) if (1..=16).contains(&c) => write(BSC + 8, c as u32),
        (1, 12) if (8..=119).contains(&c) => write(BSC + 12, c as u32),
        (1, 16) if c < 256 => write(BSC + 16, c as u32),
        (1, 20) if (626..=65534).contains(&c) && c % 2 == 0 => write(BSC + 20, c as u32),
        _ => return Err(8),
    }
    Ok(0)
}

pub(crate) mod lines {
    use super::*;
    use kernel::bsp::gic::spi;
    /// `WAIT_ANY` and bpoll line of the first device.
    const FIRST: u64 = 3;
    /// INTID per device. `None` means that the board or the device has no line.
    #[cfg(board = "rpi4")]
    const IDS: [Option<u32>; 4] = [Some(145), Some(149), Some(189), None];
    #[cfg(board = "rpi_zero2w")]
    const IDS: [Option<u32>; 4] = [None, Some(kernel::armctrl::I2C_IRQ), None, None];
    static READY: [A; 4] = [const { A::new(0) }; 4];

    /// Index of the device behind `line`, if this board has the line.
    fn slot(line: u64) -> Option<usize> {
        let k = usize::try_from(line.checked_sub(FIRST)?).ok()?;
        IDS.get(k)?.map(|_| k)
    }
    pub(crate) fn exists(line: u64) -> bool {
        slot(line).is_some()
    }
    pub(super) fn disarm(device: Device) {
        let k = device as usize;
        if let Some(id) = IDS[k] {
            spi::mask(id);
            READY[k].store(0, Release);
        }
    }
    pub(super) fn arm(device: Device) {
        disarm(device);
        if let Some(id) = IDS[device as usize] {
            #[cfg(board = "rpi4")]
            spi::route(id, sched::cpu_id());
            spi::unmask(id);
        }
    }
    /// Handles a header line. Returns whether its owner runs on this PE.
    pub(crate) fn interrupt(id: u32) -> bool {
        let Some(k) = IDS.iter().position(|&n| n == Some(id)) else {
            return false;
        };
        spi::mask(id);
        READY[k].store(1, Release);
        let owner = OWN[k].load(Acquire);
        owner != NONE && hand_over(DIR[index(owner)].cpu.load(Acquire) as usize)
    }
    pub(crate) fn allowed(i: usize, line: u64) -> bool {
        leader(i) && slot(line).is_some_and(|k| OWN[k].load(Acquire) == DIR[i].pid.load(Acquire))
    }
    pub(crate) fn ready(i: usize, line: u64) -> bool {
        allowed(i, line) && slot(line).is_some_and(|k| READY[k].load(Acquire) != 0)
    }
}
#[cfg(board = "rpi4")]
const EDGE: u32 = 1 << 27;
#[cfg(board = "rpi4")]
fn edge(v: u64) {
    field(GPIO + 0x4c, EDGE, 0);
    field(GPIO + 0x58, EDGE, 0);
    write(GPIO + 0x40, EDGE);
    if v & 1 != 0 {
        field(GPIO + 0x4c, EDGE, EDGE)
    }
    if v & 2 != 0 {
        field(GPIO + 0x58, EDGE, EDGE)
    }
}
