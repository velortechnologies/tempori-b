//! Private one-page RPC: MAC at 0, packet at 16; only one request outstanding.
//! Client supplies byte count, or RESET on link changes. Reply is WAIT,
//! a DHCP packet length, or a lease in seconds and network-order address.
pub const RESET: u64 = 2048;
pub const FRAME: usize = 16;
pub fn pack(ip: [u8; 4], seconds: u32) -> u64 {
    (seconds as u64) << 32 | u32::from_be_bytes(ip) as u64
}
pub fn unpack(v: u64) -> Option<([u8; 4], u32)> {
    let ip = (v as u32).to_be_bytes();
    let s = (v >> 32) as u32;
    (s >= 10 && (1..224).contains(&ip[0]) && ip[0] != 127 && !matches!(ip[3], 0 | 255))
        .then_some((ip, s))
}
pub fn inbound(f: &[u8]) -> bool {
    f.len() >= 282 && f[12..15] == [8, 0, 69] && f[23] == 17 && f[34..38] == [0, 67, 0, 68]
}
pub fn outbound(f: &[u8], mac: [u8; 6]) -> bool {
    f.len() == 342
        && f[..6] == [255; 6]
        && f[6..12] == mac
        && f[12..16] == [8, 0, 69, 0]
        && f[16..18] == 328u16.to_be_bytes()
        && f[20..22] == [0, 0]
        && f[23] == 17
        && f[26..34] == [0, 0, 0, 0, 255, 255, 255, 255]
        && f[34..40] == [0, 68, 0, 67, 1, 52]
        && f[42..45] == [1, 1, 6]
        && f[70..76] == mac
        && f[278..284] == [99, 130, 83, 99, 53, 1]
        && matches!(f[284], 1 | 3)
}
#[cfg(test)]
#[test]
fn filter() {
    let mut b = [0; 342];
    let mac = [2; 6];
    crate::dhcp::request(&mut b, mac, [1; 4], None);
    assert!(outbound(&b, mac));
    assert!(!inbound(&b));
    b[37] = 80;
    assert!(!outbound(&b, mac));
    b[34..38].copy_from_slice(&[0, 67, 0, 68]);
    assert!(inbound(&b));
    for i in 0..282 {
        assert!(!inbound(&b[..i]));
        assert!(!outbound(&b[..i], mac))
    }
}
#[test]
#[cfg(test)]
fn lease_limits() {
    let a = [10, 1, 2, 3];
    assert_eq!(unpack(pack(a, 3600)), Some((a, 3600)));
    for x in [0, 342, RESET, pack(a, 9), pack([224, 1, 2, 3], 3600)] {
        assert_eq!(unpack(x), None)
    }
}

pub const READY: u64 = 0x44_48_43_50;
