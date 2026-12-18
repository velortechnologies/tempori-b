//! PL011 console on BCM283x (Zero 2 W / QEMU `raspi3ap`).

use super::{GPIO_BASE, PL011_BASE, UART_FBRD, UART_IBRD};
use crate::bsp::pl011;

fn pl011_base() -> u64 {
    PL011_BASE
}

/// Mux GPIO14/15 to UART0 ALT0, then program baud.
pub fn boot_init(_dtb: *const u8) {
    // GPFSEL1: GPIO14 and GPIO15 = ALT0 (TXD0 / RXD0), same packing as Pi 4 bring-up.
    let reg = GPIO_BASE + 4;
    crate::mmio::write32(
        reg,
        (crate::mmio::read32(reg) & !(0x3f << 12)) | (0x24 << 12),
    );
    pl011::reinit_baud_divisors_at(pl011_base(), UART_IBRD, UART_FBRD);
}

pub fn putb(byte: u8) {
    pl011::putb_at(pl011_base(), byte);
}

pub fn puts(s: &str) {
    pl011::puts_crlf(putb, s);
}

pub fn hex_nibble(n: u8) {
    let d = if n < 10 { b'0' + n } else { b'a' + (n - 10) };
    putb(d);
}

pub fn put_u64_decimal(mut n: u64) {
    if n == 0 {
        putb(b'0');
        return;
    }
    let mut tmp = [0u8; 20];
    let mut i = tmp.len();
    while n > 0 {
        i -= 1;
        tmp[i] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    for b in &tmp[i..] {
        putb(*b);
    }
}

/// Polled boot console only.
pub fn read_byte() -> u8 {
    while crate::mmio::read32(PL011_BASE + pl011::UARTFR) & (1 << 4) != 0 {
        core::hint::spin_loop();
    }
    crate::mmio::read32(PL011_BASE + pl011::UARTDR) as u8
}
