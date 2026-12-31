//! Checks the I2C1 lease and its interrupt line. PID 0 supervises, the children hold the lease.
#![no_std]
#![no_main]
use tempori::{
    bpoll::{Bpoll, Event, Fd, READABLE, Token},
    dynamic::*,
    exit,
    header::{
        controller::{self, *},
        *,
    },
    process::*,
    write,
};

const DRIVER: &[u8] = b"/sbin/i2cd";
const SELF: &[u8] = b"/sbin/i2ccheck";
/// Child roles in the start argument.
const HOLDER: u64 = 1;
const STRANGER: u64 = 2;
/// Device on the emulated bus: register `0x0f` reads `0x6b`.
const DEVICE: u8 = 0x6a;
const ABSENT: u8 = 0x50;
const NACK: u64 = 10;
const DENIED: u64 = 8;

const LINE: Token = Token(7);
/// Limit for an event that must come. A loaded host can run the cores late.
const EXPECTED_NS: u64 = 1_000_000_000;
/// Wait for an event that must not come.
const QUIET_NS: u64 = 2_000_000;

fn join(p: Pid) {
    assert_eq!(wait(p, now() + 4 * EXPECTED_NS), Ok(0));
}

/// Reads the device through `i2cd` on `cpu`, then restarts the driver.
fn driver_on(cpu: u8) {
    let p = Launch::held(cpu).spawn(DRIVER, 0).unwrap();
    grant(p, Device::I2c1).unwrap();
    assert_eq!(grant(p, Device::I2c1), Err(2));
    resume(p).unwrap();
    let mut bus = I2c::new(p);
    let mut id = [0];
    for _ in 0..16 {
        bus.read_reg(DEVICE, 0x0f, &mut id).unwrap();
        assert_eq!(id, [0x6b]);
    }
    assert_eq!(bus.read_reg(ABSENT, 0, &mut id), Err(NACK));
    let mut many = [0; 7];
    bus.read_reg(DEVICE, 0x0c, &mut many).unwrap();
    assert_eq!(many, [0x0c, 0x0d, 0x0e, 0x6b, 0x10, 0x11, 0x12]);
    kill(p).unwrap();
    assert_eq!(wait(p, now() + 1_000_000_000), Ok(KILLED));
    // The lease ends with its process.
    assert_eq!(grant(p, Device::I2c1), Err(3));
}

/// Waits for the interrupt line through a descriptor.
fn holder() -> ! {
    let poll = Bpoll::new().unwrap();
    let fd = Fd::interrupt(Interrupt::I2c).unwrap();
    poll.register(fd, LINE, READABLE).unwrap();
    let fired = |limit| {
        let mut events = [Event::default(); 1];
        match poll.wait(&mut events, now() + limit).unwrap() {
            0 => false,
            _ => {
                assert!(events[0].token == LINE && events[0].flags == READABLE);
                true
            }
        }
    };
    bsc_init().unwrap();
    controller::write(STATUS, 0x302).unwrap();
    line(ARM).unwrap();
    assert!(!fired(QUIET_NS));
    controller::write(ADDRESS, DEVICE as u64).unwrap();
    controller::write(LENGTH, 1).unwrap();
    // Start a write. The empty FIFO raises the interrupt.
    controller::write(CONTROL, 0x8280).unwrap();
    assert!(fired(EXPECTED_NS));
    controller::write(CONTROL, 0x30).unwrap();
    line(DISARM).unwrap();
    assert!(!fired(QUIET_NS));
    exit(0)
}

fn stranger() -> ! {
    assert_eq!(Fd::interrupt(Interrupt::I2c).err(), Some(DENIED));
    assert_eq!(
        wait_any([None, None], 0, Interrupt::I2c, now()),
        Err(DENIED)
    );
    assert_eq!(bsc_init(), Err(DENIED));
    exit(0)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn _start(args: *const u64) -> ! {
    match unsafe { args.read_unaligned() } {
        HOLDER => holder(),
        STRANGER => stranger(),
        _ => (),
    }
    let p = Launch::held(2).spawn(SELF, STRANGER).unwrap();
    // The board mediates the I2C controller only.
    for other in [Device::Gpio, Device::Genet, Device::Wifi] {
        assert_eq!(grant(p, other), Err(3));
    }
    resume(p).unwrap();
    join(p);
    write(b"i2ccheck: lease rules OK\n");
    for cpu in 1..=3 {
        let p = Launch::held(cpu).spawn(SELF, HOLDER).unwrap();
        grant(p, Device::I2c1).unwrap();
        resume(p).unwrap();
        join(p);
    }
    write(b"i2ccheck: bpoll line on CPU1..3 OK\n");
    for cpu in 1..=3 {
        driver_on(cpu);
    }
    write(b"i2ccheck: i2cd on CPU1..3 OK\n");
    exit(0)
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    write(b"i2ccheck: assertion failed\n");
    exit(info.location().map_or(1, |l| u64::from(l.line())))
}
