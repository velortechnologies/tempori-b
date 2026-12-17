pub fn mailbox(addr: u16, size: u16) -> bool {
    addr >= 0x1000 && (16..=1024).contains(&size) && addr as usize + size as usize <= 65536
}
pub fn request(b: &mut [u8], ctr: u8, index: u16, sub: u8, data: &[u8]) {
    b.fill(0);
    b[0] = 10;
    b[5] = 3 | (ctr << 4);
    b[7] = 0x20;
    b[8] = if data.is_empty() {
        0x40
    } else {
        0x23 | ((4 - data.len()) as u8) << 2
    };
    b[9..11].copy_from_slice(&index.to_le_bytes());
    b[11] = sub;
    b[12..12 + data.len()].copy_from_slice(data)
}
pub fn response(
    b: &[u8],
    previous: u8,
    index: u16,
    sub: u8,
    write: bool,
    out: &mut [u8],
) -> Result<(), u64> {
    if b.len() < 16
        || b[5] & 0x8f != 3
        || (previous != 0 && (b[5] >> 4) == previous)
        || (b[7] >> 4 != 3 && !(b[7] >> 4 == 2 && b[8] == 0x80))
        || b[9..11] != index.to_le_bytes()
        || b[11] != sub
    {
        return Err(9);
    }
    let n = u16::from_le_bytes([b[0], b[1]]) as usize;
    if n < 10 || n + 6 > b.len() {
        return Err(9);
    }
    let c = b[8];
    if c == 0x80 {
        return Err((u32::from_le_bytes(b[12..16].try_into().unwrap()) as u64).max(1));
    }
    if write {
        return if c == 0x60 { Ok(()) } else { Err(9) };
    }
    if !matches!(c, 0x43 | 0x47 | 0x4b | 0x4f) {
        return Err(12);
    }
    let len = 4 - ((c >> 2) & 3) as usize;
    out.fill(0);
    out[0] = len as u8;
    out[1..1 + len].copy_from_slice(&b[12..12 + len]);
    Ok(())
}
#[cfg(test)]
#[test]
fn sdo() {
    let mut b = [0; 32];
    let mut out = [0; 5];
    for n in 1..=4 {
        request(&mut b, 1, 0x1018, 2, &[5; 4][..n]);
        assert_eq!(b[8], 0x23 + 4 * (4 - n) as u8);
        b[7] = 0x30;
        b[8] = 0x60;
        assert_eq!(response(&b, 0, 0x1018, 2, true, &mut out), Ok(()));
        b[8] = 0x43 + 4 * (4 - n) as u8;
        response(&b, 0, 0x1018, 2, false, &mut out).unwrap();
        assert_eq!(out[0], n as u8);
        assert_eq!(&out[1..=n], &[5; 4][..n]);
    }
    b[8] = 0x80;
    b[12..16].copy_from_slice(&0x06020000u32.to_le_bytes());
    assert_eq!(response(&b, 0, 0x1018, 2, false, &mut out), Err(0x06020000));
    assert!(response(&b, 1, 0x1018, 2, false, &mut out).is_err());
    b[7] = 0x20;
    assert_eq!(response(&b, 0, 0x1018, 2, false, &mut out), Err(0x06020000));
    b[7] = 0x30;
    b[8] = 0x41;
    assert_eq!(response(&b, 0, 0x1018, 2, false, &mut out), Err(12));
    assert!(!mailbox(0x120, 32));
    assert!(!mailbox(65530, 16));
    assert!(mailbox(0x1000, 128))
}
