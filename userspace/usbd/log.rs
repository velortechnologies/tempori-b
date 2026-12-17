//! Serial log helpers shared by the `usbd` backends.

use tempori::write;
use tempori_usb::descriptor::MsdInterface;

/// Writes `v` as eight lowercase hex digits.
pub fn write_hex8(v: u32) {
    let mut buf = [0u8; 8];
    for (i, digit) in buf.iter_mut().enumerate() {
        *digit = hex_digit(((v >> (28 - i * 4)) & 0xf) as u8);
    }
    write(&buf);
}

/// Writes `v` as two lowercase hex digits.
pub fn write_hex2(v: u8) {
    write(&[hex_digit(v >> 4), hex_digit(v & 0xf)]);
}

/// Writes `v` in decimal.
pub fn write_dec(mut v: u32) {
    if v == 0 {
        write(b"0");
        return;
    }
    let mut buf = [0u8; 10];
    let mut i = buf.len();
    while v != 0 {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
    }
    write(&buf[i..]);
}

/// Prints the parsed mass-storage layout: `usbd: msd if=0 in=0x81 out=0x02 mps=512`.
pub fn write_msd(msd: &MsdInterface) {
    write(b"usbd: msd if=");
    write_dec(u32::from(msd.interface));
    write(b" in=0x");
    write_hex2(msd.bulk_in.address);
    write(b" out=0x");
    write_hex2(msd.bulk_out.address);
    write(b" mps=");
    write_dec(u32::from(msd.bulk_in.max_packet));
    write(b"\n");
}

fn hex_digit(n: u8) -> u8 {
    if n < 10 { b'0' + n } else { b'a' + n - 10 }
}
