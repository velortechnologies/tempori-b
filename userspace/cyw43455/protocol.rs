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

/// SDPCM data channel, BCDC v2. Length excludes SDIO word padding.
pub fn wrap(buf: &mut [u8], seq: u8, frame: &[u8]) -> Result<usize, u64> {
    if !(14..=1514).contains(&frame.len()) {
        return Err(80);
    }
    let len = 16 + frame.len().max(60);
    let n = (len + 3) & !3;
    let b = buf.get_mut(..n).ok_or(80u64)?;
    b.fill(0);
    b[..2].copy_from_slice(&(len as u16).to_le_bytes());
    b[2..4].copy_from_slice(&(!(len as u16)).to_le_bytes());
    b[4] = seq;
    b[5] = 2;
    b[7] = 12;
    b[12] = 0x20;
    b[16..16 + frame.len()].copy_from_slice(frame);
    Ok(n)
}
pub fn data(b: &[u8]) -> Option<&[u8]> {
    if b.len() < 12 || b[5] & 15 != 2 || b[7] < 12 {
        return None;
    }
    let len = u16::from_le_bytes([b[0], b[1]]);
    if len != !u16::from_le_bytes([b[2], b[3]]) {
        return None;
    }
    let p = b.get(b[7] as usize..len as usize)?;
    if p.len() < 4 || p[0] >> 4 != 2 || p[2] & 15 != 0 {
        return None;
    }
    let f = p.get(4 + 4 * p[3] as usize..)?;
    (14..=1514).contains(&f.len()).then_some(f)
}
#[test]
#[cfg(test)]
fn data_wire() {
    let mut buf = [0; 1536];
    for n in [14, 60, 61, 512, 1514] {
        let f = [9; 1514];
        let size = wrap(&mut buf, 255, &f[..n]).unwrap();
        assert_eq!(size % 4, 0);
        assert_eq!(data(&buf[..size]).unwrap()[..n], f[..n]);
        assert!(data(&buf[..15 + n]).is_none());
        buf[5] = 1;
        assert!(data(&buf).is_none());
        buf[5] = 2;
        buf[7] = 255;
        buf[0] ^= 1;
        assert!(data(&buf).is_none());
    }
}

/// Firmware indications only, never events carried on the Ethernet data channel.
pub fn link_down(b: &[u8]) -> bool {
    if b.len() < 12 || b[5] & 15 != 1 || b[7] < 12 {
        return false;
    }
    let off = b[7] as usize;
    if off + 4 > b.len() {
        return false;
    }
    let p = off + 4 + 4 * b[off + 3] as usize;
    p + 36 <= b.len()
        && b[p + 12..p + 14] == [0x88, 0x6c]
        && b[p + 28..p + 32] == 16u32.to_be_bytes()
        && b[p + 27] & 1 == 0
}
#[test]
#[cfg(test)]
fn loss_event() {
    let mut b = [0; 54];
    b[5] = 1;
    b[7] = 12;
    b[28..30].copy_from_slice(&[0x88, 0x6c]);
    b[47] = 16;
    assert!(link_down(&b));
    for i in 0..52 {
        assert!(!link_down(&b[..i]))
    }
    b[43] = 1;
    assert!(!link_down(&b));
    b[43] = 0;
    b[5] = 2;
    assert!(!link_down(&b));
}
