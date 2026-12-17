pub fn encode(b: &mut [u8; 1514], mac: [u8; 6], idx: u8, cmd: u8, address: u32, n: usize) -> usize {
    b.fill(0);
    b[..6].fill(255);
    b[6..12].copy_from_slice(&mac);
    b[12..14].copy_from_slice(&[0x88, 0xa4]);
    b[14..16].copy_from_slice(&(0x1000u16 | (n as u16 + 12)).to_le_bytes());
    b[16] = cmd;
    b[17] = idx;
    b[18..22].copy_from_slice(&address.to_le_bytes());
    b[22..24].copy_from_slice(&(n as u16).to_le_bytes());
    (28 + n).max(60)
}
pub fn response(b: &[u8], tx: &[u8; 1514], n: usize) -> Option<u16> {
    if b.len() < 28 + n || b[..6] != tx[..6] || b[12..18] != tx[12..18] || b[20..24] != tx[20..24] {
        return None;
    }
    // Auto-increment and broadcast commands may return a modified ADP.
    if !matches!(tx[16],1..=3|7..=9|13) && b[18..20] != tx[18..20] {
        return None;
    }
    Some(u16::from_le_bytes([b[n + 26], b[n + 27]]))
}
#[cfg(test)]
#[test]
fn wire() {
    let mut t = [0; 1514];
    assert_eq!(encode(&mut t, [2; 6], 1, 7, 0x01300000, 2), 60);
    assert_eq!(&t[12..24], &[136, 164, 14, 16, 7, 1, 0, 0, 48, 1, 2, 0]);
    let mut b = t;
    b[18] = 1;
    b[28] = 1;
    assert_eq!(response(&b, &t, 2), Some(1));
    for n in 0..30 {
        assert_eq!(response(&b[..n], &t, 2), None)
    }
    for j in [0, 12, 14, 16, 17, 20, 22, 23] {
        b[j] ^= 1;
        assert_eq!(response(&b, &t, 2), None);
        b[j] ^= 1;
    }
    assert_eq!(encode(&mut t, [2; 6], 0, 4, 0x00010001, 1486), 1514);
    assert_eq!(response(&t, &t, 1486), Some(0));
    b = t;
    b[18] = 2;
    assert_eq!(response(&b, &t, 1486), None);
}
