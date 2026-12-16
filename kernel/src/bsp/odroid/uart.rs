//! Meson AO UART (serial0). Keep inherited pinmux, clock and 115200 baud.
use crate::mmio;
const UART: u64 = 0xff80_3000;
const TX_FULL: u32 = 1 << 21;
pub fn boot_init(_: *const u8) {}
pub fn putb(byte: u8) {
    while mmio::read32(UART + 0x0c) & TX_FULL != 0 {
        core::hint::spin_loop();
    }
    mmio::write32(UART, u32::from(byte));
}
pub fn puts(s: &str) {
    for b in s.bytes() {
        if b == b'\n' {
            putb(b'\r');
        }
        putb(b);
    }
}
pub fn hex_nibble(v: u8) {
    putb(b"0123456789abcdef"[usize::from(v & 15)]);
}
pub fn put_u64_decimal(mut v: u64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    for &b in &buf[i..] {
        putb(b);
    }
}
