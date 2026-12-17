#![no_std]
#![no_main]
use tempori::{exit, header::I2c, write};
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(args: *const u64) -> ! {
    if unsafe { args.read_unaligned() } == 1 {
        use tempori::header::{Gpio, Pull};
        let mut io = Gpio::open("/bird/dev/gpio0").unwrap();
        io.input(22, Pull::Down).unwrap();
        assert!(io.read(22).unwrap());
        for (a, b) in [(17, 27), (27, 17)] {
            io.input(b, Pull::Off).unwrap();
            for high in [true, false, true, false] {
                io.input(a, if high { Pull::Up } else { Pull::Down })
                    .unwrap();
                tempori::dynamic::sleep_until(tempori::process::now() + 1_000_000);
                assert_eq!(io.read(b).unwrap(), high);
            }
        }
        io.input(27, Pull::Off).unwrap();
        io.output(17, false).unwrap();
        for i in 0..32 {
            let h = i % 2 == 0;
            io.arm_edge(27, h, !h).unwrap();
            io.output(17, h).unwrap();
            io.wait_edge(27).unwrap();
            assert_eq!(io.read(27).unwrap(), h);
        }
        io.input(17, Pull::Down).unwrap();
        write(b"gpio: 16 rising + 16 falling IRQ OK\n");
        exit(0)
    }

    let mut bus = I2c::open("/bird/dev/i2c0").unwrap_or_else(|_| exit(3));
    let mut buf = [0];
    for _ in 0..16 {
        bus.read_reg(0x6a, 0x0f, &mut buf).unwrap();
    }
    let hex = b"0123456789abcdef";
    let mut msg = *b"imu: WHO_AM_I=0x00\n";
    msg[16] = hex[(buf[0] >> 4) as usize];
    msg[17] = hex[(buf[0] & 15) as usize];
    write(&msg);
    exit(if buf[0] == 0x6b { 0 } else { 11 })
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(216)
}
