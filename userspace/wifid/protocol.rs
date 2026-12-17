//! Byte-mode SDIO argument encoding. Zero count means 512, never empty.
pub fn direct(write: bool, f: u8, a: u32, b: u8) -> Result<u32, u64> {
    if f > 2 || a >= 1 << 17 {
        return Err(3);
    }
    Ok(((write as u32) << 31) | ((f as u32) << 28) | (a << 9) | b as u32)
}
pub fn extended(write: bool, f: u8, a: u32, len: usize, inc: bool) -> Result<u32, u64> {
    if f == 0 || !(1..=512).contains(&len) || inc && a.saturating_add(len as u32) > 1 << 17 {
        return Err(3);
    }
    Ok(direct(write, f, a, 0)? | ((inc as u32) << 26) | (len as u32 & 511))
}
pub fn chunk(addr: u32, left: usize) -> usize {
    left.min(512).min(0x8000 - (addr as usize & 0x7fff))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counts() {
        assert_eq!(extended(true, 1, 0x8000, 512, true), Ok(0x95000000));
        assert_eq!(extended(false, 2, 0, 1, false), Ok(0x20000001));
        for n in [0, 513] {
            assert!(extended(false, 1, 0, n, true).is_err())
        }
    }
    #[test]
    fn bounds() {
        assert!(direct(false, 3, 0, 0).is_err());
        assert!(direct(false, 0, 0x20000, 0).is_err());
        assert!(extended(true, 1, 0x1ffff, 2, true).is_err());
        assert_eq!(chunk(0x7ffc, 512), 4);
        assert_eq!(chunk(0x8000, 700), 512);
    }
}

pub fn response(b: &[u8], id: u16, cmd: u32) -> Result<Option<&[u8]>, u64> {
    if b.len() < 12 {
        return Err(51);
    }
    let n = u16::from_le_bytes([b[0], b[1]]);
    if n != !u16::from_le_bytes([b[2], b[3]]) || n < 12 || n as usize > b.len() {
        return Err(51);
    }
    if b[5] & 15 != 0 {
        return Ok(None);
    }
    let off = b[7] as usize;
    if off < 12 || off + 16 > n as usize {
        return Err(52);
    }
    let c = &b[off..n as usize];
    if u16::from_le_bytes([c[10], c[11]]) != id {
        return Ok(None);
    }
    if c[0..4] != cmd.to_le_bytes() || c[8] & 1 != 0 {
        return Err(53);
    }
    let size = u32::from_le_bytes(c[4..8].try_into().unwrap()) as usize;
    Ok(Some(&c[16..][..size.min(c.len() - 16)]))
}
#[cfg(test)]
#[test]
fn control_bounds() {
    let mut b = [0u8; 34];
    b[..4].copy_from_slice(&[34, 0, 221, 255]);
    b[7] = 12;
    b[12] = 1;
    b[16] = 6;
    b[22] = 2;
    assert_eq!(response(&b, 2, 1).unwrap().unwrap().len(), 6);
    for n in 0..34 {
        assert!(response(&b[..n], 2, 1).is_err())
    }
    assert_eq!(response(&b, 3, 1), Ok(None));
    b[7] = 255;
    assert!(response(&b, 2, 1).is_err());
}

pub fn window_bytes(addr: u32) -> [u8; 3] {
    let [_, lo, mid, hi] = addr.to_le_bytes();
    [lo & 0x80, mid, hi]
}
#[cfg(test)]
#[test]
fn chip_windows() {
    assert_eq!(window_bytes(0x180000fc), [0, 0, 0x18]);
    assert_eq!(window_bytes(0x1810a000), [0x80, 0x10, 0x18]);
    assert_eq!(window_bytes(0x198000), [0x80, 0x19, 0]);
    for offset in 0..0x8000 {
        assert_eq!(window_bytes(0x18000000 + offset), [0, 0, 0x18]);
    }
}
