#![no_std]
#![no_main]
use tempori::{dynamic::sleep_until, exit, header::I2c, process::now, write};
const ADDR: u8 = 0x6a;
fn sample(bus: &mut I2c) -> Result<(), u64> {
    let mut id = [0];
    bus.read_reg(ADDR, 15, &mut id)?;
    if id != [0x6b] {
        return Err(11);
    }
    let mut old = [0; 3];
    bus.read_reg(ADDR, 16, &mut old)?;
    if old[2] & 0x81 != 0 {
        return Err(2);
    }
    let result = (|| {
        bus.write(ADDR, &[18, old[2] | 0x44])?;
        bus.write(ADDR, &[16, 0x40, 0x40])?;
        sleep_until(now() + 120_000_000);
        let mut s = [0];
        bus.read_reg(ADDR, 0x1e, &mut s)?;
        if s[0] & 3 != 3 {
            return Err(11);
        }
        write(b"imu: WHO_AM_I=0x6b\n");
        for (reg, name) in [(0x22, b"gyro "), (0x28, b"accel")] {
            let mut data = [0; 6];
            bus.read_reg(ADDR, reg, &mut data)?;
            write(name);
            for pair in data.chunks_exact(2) {
                let n = i16::from_le_bytes([pair[0], pair[1]]);
                let mut v = n.unsigned_abs();
                let mut digits = *b" +00000";
                if n < 0 {
                    digits[1] = b'-'
                }
                for digit in digits[2..].iter_mut().rev() {
                    *digit += (v % 10) as u8;
                    v /= 10;
                }
                write(&digits);
            }
            write(b"\n")
        }
        Ok(())
    })();
    let restore = bus.write(ADDR, &[16, old[0], old[1]]);
    let cfg = bus.write(ADDR, &[18, old[2]]);
    restore?;
    cfg?;
    result
}
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    let r = I2c::open("/bird/dev/i2c0").and_then(|mut b| sample(&mut b));
    exit(r.err().unwrap_or(0))
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(218)
}
