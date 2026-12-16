//! Shared PL011 register layout and MMIO helpers (BSP-internal).

use crate::mmio;

pub const UARTDR: u64 = 0x000;
pub const UARTFR: u64 = 0x018;
pub const UARTCR: u64 = 0x030;
pub const UARTIBRD: u64 = 0x024;
pub const UARTFBRD: u64 = 0x028;
pub const UARTLCR_H: u64 = 0x02C;

/// Wait until TX FIFO is empty and the shift register is idle (PL011 `UARTFR`: TXFE=1, BUSY=0).
pub fn drain_tx(base: u64) {
    let mut iters: u32 = 0;
    loop {
        let fr = mmio::read32(base + UARTFR);
        if fr & 0x88 == 0x80 {
            break;
        }
        iters = iters.wrapping_add(1);
        if iters >= 500_000 {
            break;
        }
        core::hint::spin_loop();
    }
}

pub fn tx_ready(base: u64) -> bool {
    (mmio::read32(base + UARTFR) & (1 << 5)) == 0
}

/// PL011 text: Unix LF → CRLF for dumb serial hosts; leaves existing `\r\n` as-is.
pub fn puts_crlf(mut emit: impl FnMut(u8), s: &str) {
    let mut prev_was_cr = false;
    for c in s.bytes() {
        if c == b'\n' && !prev_was_cr {
            emit(b'\r');
        }
        emit(c);
        prev_was_cr = c == b'\r';
    }
}

pub fn putb_at(base: u64, byte: u8) {
    while !tx_ready(base) {
        core::hint::spin_loop();
    }
    mmio::write32(base + UARTDR, u32::from(byte));
}

pub fn reinit_baud_divisors_at(base: u64, ibrd: u32, fbrd: u32) {
    drain_tx(base);
    mmio::write32(base + UARTCR, 0);
    mmio::write32(base + UARTIBRD, ibrd);
    mmio::write32(base + UARTFBRD, fbrd);
    mmio::write32(base + UARTLCR_H, 0x70);
    mmio::write32(base + UARTCR, 0x301);
}

#[cfg(board = "rpi5")]
pub fn read_divisors_at(base: u64) -> (u32, u32) {
    (mmio::read32(base + UARTIBRD), mmio::read32(base + UARTFBRD))
}

#[cfg(board = "rpi5")]
pub fn puts_at(base: u64, s: &str) {
    puts_crlf(|b| putb_at(base, b), s);
}

#[cfg(board = "rpi5")]
fn put_u32_hex_at(base: u64, val: u32) {
    putb_at(base, b'0');
    putb_at(base, b'x');
    for s in (0..8).rev() {
        let n = ((val >> (s * 4)) & 0xf) as u8;
        putb_at(base, if n < 10 { b'0' + n } else { b'a' + (n - 10) });
    }
}

#[cfg(board = "rpi5")]
pub fn put_u64_hex_at(base: u64, mut n: u64) {
    putb_at(base, b'0');
    putb_at(base, b'x');
    let mut buf = [0u8; 16];
    let mut i = buf.len();
    if n == 0 {
        putb_at(base, b'0');
        return;
    }
    while n > 0 {
        i -= 1;
        let d = (n & 0xf) as u8;
        buf[i] = if d < 10 { b'0' + d } else { b'a' + (d - 10) };
        n >>= 4;
    }
    for &b in &buf[i..] {
        putb_at(base, b);
    }
}

#[cfg(board = "rpi5")]
pub fn put_u64_decimal_at(base: u64, mut n: u64) {
    if n == 0 {
        putb_at(base, b'0');
        return;
    }
    let mut tmp = [0u8; 20];
    let mut i = tmp.len();
    while n > 0 {
        i -= 1;
        tmp[i] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    for &b in &tmp[i..] {
        putb_at(base, b);
    }
}

#[cfg(board = "rpi5")]
pub fn puts_mmio_peek_pl011_line(wire_base: u64, peek_base: u64) {
    let fr = mmio::read32(peek_base + UARTFR);
    let ibrd = mmio::read32(peek_base + UARTIBRD);
    puts_at(wire_base, "temporis pi5 probe: mmiopeek base=");
    put_u64_hex_at(wire_base, peek_base);
    puts_at(wire_base, " FR=");
    put_u32_hex_at(wire_base, fr);
    puts_at(wire_base, " IBRD=");
    put_u64_decimal_at(wire_base, u64::from(ibrd));
    puts_at(wire_base, "\r\n");
}
