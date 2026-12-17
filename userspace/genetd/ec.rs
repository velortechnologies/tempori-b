// Fixed read-only BRD. AL Status only; no AL Control or process outputs.
pub fn request(mac: [u8; 6], idx: u8) -> [u8; 60] {
    let mut b = [0; 60];
    b[..6].fill(255);
    b[6..12].copy_from_slice(&mac);
    b[12..24].copy_from_slice(&[0x88, 0xa4, 14, 0x10, 7, idx, 0, 0, 0x30, 1, 2, 0]);
    b
}
pub fn parse(b: &[u8], idx: u8) -> Option<(u16, u16)> {
    if b.len() < 30
        || b[..6] != [255; 6]
        || b[12..18] != [0x88, 0xa4, 14, 0x10, 7, idx]
        || b[20..24] != [0x30, 1, 2, 0]
    {
        return None;
    }
    let wc = u16::from_le_bytes([b[28], b[29]]);
    if wc == 0 || u16::from_le_bytes([b[18], b[19]]) != wc {
        return None;
    }
    Some((wc, u16::from_le_bytes([b[26], b[27]])))
}
#[cfg(test)]
#[test]
fn response() {
    let mut b = request([2; 6], 42);
    assert_eq!(parse(&b, 42), None);
    b[18] = 1;
    b[26] = 1;
    b[28] = 1;
    assert_eq!(parse(&b, 42), Some((1, 1)));
    for n in 0..30 {
        assert_eq!(parse(&b[..n], 42), None)
    }
    assert_eq!(parse(&b, 43), None);
    b[16] = 8;
    assert_eq!(parse(&b, 42), None);
}
