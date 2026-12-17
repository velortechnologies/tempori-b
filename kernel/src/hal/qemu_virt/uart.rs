//! PL011 console on QEMU virt and BCM2711.

use super::{PL011_BASE, UART_FBRD, UART_IBRD};
use crate::bsp::pl011;

fn pl011_base() -> u64 {
    PL011_BASE
}

/// Early UART init before the normal boot path (`kernel_rust_entry`).
pub fn boot_init(_dtb: *const u8) {
    #[cfg(board = "rpi4")]
    {
        // GPFSEL1: GPIO14 and 15 = ALT0 (TXD0 and RXD0).
        let reg = 0xfe20_0004;
        crate::mmio::write32(
            reg,
            (crate::mmio::read32(reg) & !(0x3f << 12)) | (0x24 << 12),
        );
    }
    init();
}

fn init() {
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

/// Polled boot console only. RXFE is high while the receive FIFO is empty.
pub fn read_byte() -> u8 {
    while crate::mmio::read32(PL011_BASE + pl011::UARTFR) & (1 << 4) != 0 {
        core::hint::spin_loop();
    }
    crate::mmio::read32(PL011_BASE + pl011::UARTDR) as u8
}
