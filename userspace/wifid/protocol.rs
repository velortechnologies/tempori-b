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
