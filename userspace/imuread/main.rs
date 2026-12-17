#![no_std]
#![no_main]
use tempori::{exit, header::I2c, write};
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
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
