#![no_std]
#![no_main]
use tempori::{dynamic::*, exit, header::*, process::*, write};
fn start(path: &[u8], dev: Device, cpu: u8) -> Pid {
    let p = Launch {
        cpu,
        priority: 12,
        policy: Policy::Fifo,
        held: true,
        peer: None,
    }
    .spawn(path, 0)
    .unwrap();
    grant(p, dev).unwrap();
    assert_eq!(grant(p, dev), Err(2));
    resume(p).unwrap();
    p
}
fn stop(p: Pid, dev: Device) {
    kill(p).unwrap();
    assert_eq!(wait(p, now() + 1_000_000_000), Ok(KILLED));
    assert_eq!(grant(p, dev), Err(3));
}
fn probe() {
    let p = start(b"/sbin/i2cd", Device::I2c1, 3);
    let mut bus = I2c::new(p);
    let mut id = [0];
    for _ in 0..16 {
        if let Err(e) = bus.read_reg(0x6a, 0x0f, &mut id) {
            write(b"i2c: error\n");
            exit(100 + e)
        }
        assert_eq!(id, [0x6b]);
    }
    write(b"i2c: 0x6a WHO_AM_I=0x6b x16 OK\n");
    stop(p, Device::I2c1)
}
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    write(b"header: supervisor online\n");
    assert_eq!(controller::gpio(17, 0, 0), Err(8));
    assert_eq!(controller::bsc_init(), Err(8));
    let p = start(b"/sbin/gpiod", Device::Gpio, 2);
    let mut io = Gpio::new(p);
    assert_eq!(io.read(14), Err(8));
    assert_eq!(io.output(22, false), Err(8));
    io.input(22, Pull::Down).unwrap();
    assert!(io.read(22).unwrap());
    write(b"gpio: GPIO22 HIGH, protected pins denied\n");
    for (a, b) in [(17, 27), (27, 17)] {
        io.input(b, Pull::Off).unwrap();
        for hi in [true, false, true, false] {
            io.input(a, if hi { Pull::Up } else { Pull::Down }).unwrap();
            sleep_until(now() + 1_000_000);
            assert_eq!(io.read(b).unwrap(), hi);
        }
    }
    write(b"gpio: 17 <-> 27 pulls OK\n");
    io.input(27, Pull::Off).unwrap();
    for i in 0..32 {
        io.output(17, i % 2 == 0).unwrap();
        assert_eq!(io.read(27).unwrap(), i % 2 == 0)
    }
    io.input(17, Pull::Down).unwrap();
    write(b"gpio: 17 -> 27 loopback x32 OK\n");
    probe();
    probe();
    stop(p, Device::Gpio);
    write(b"header: restart + stale PID OK\n");
    exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    write(b"header: assertion failed\n");
    exit(215)
}
