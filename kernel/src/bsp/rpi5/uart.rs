//! PL011 console on Raspberry Pi 5.

use core::sync::atomic::{AtomicU64, Ordering};

use super::PL011_BASE;
use crate::bsp::pl011;

static PL011_MMIO_BASE: AtomicU64 = AtomicU64::new(0);

#[inline]
fn pl011_base() -> u64 {
    let v = PL011_MMIO_BASE.load(Ordering::Relaxed);
    if v == 0 { PL011_BASE } else { v }
}

/// Early UART hook: **BSP [`PL011_BASE`] only** at boot — full FDT UART enumeration from the live
/// firmware blob wedged the lab wire during bring-up (2026-04).
pub fn boot_init(_dtb: *const u8) {}

#[allow(dead_code)]
pub fn read_divisors() -> (u32, u32) {
    pl011::read_divisors_at(pl011_base())
}

pub fn putb(byte: u8) {
    let b = pl011_base();
    while !pl011::tx_ready(b) {
        core::hint::spin_loop();
    }
    crate::mmio::write32(b + pl011::UARTDR, u32::from(byte));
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

pub fn reinit_baud_divisors_at(base: u64, ibrd: u32, fbrd: u32) {
    pl011::reinit_baud_divisors_at(base, ibrd, fbrd);
}

pub fn puts_mmio_peek_pl011_line(peek_base: u64) {
    pl011::puts_mmio_peek_pl011_line(pl011_base(), peek_base);
}

pub fn puts_at(base: u64, s: &str) {
    pl011::puts_at(base, s);
}

pub fn put_u64_hex_at(base: u64, n: u64) {
    pl011::put_u64_hex_at(base, n);
}

pub fn put_u64_decimal_at(base: u64, n: u64) {
    pl011::put_u64_decimal_at(base, n);
}

pub fn read_divisors_at(base: u64) -> (u32, u32) {
    pl011::read_divisors_at(base)
}
