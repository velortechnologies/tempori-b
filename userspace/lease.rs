//! Private one-page RPC: MAC at 0, packet at 16; only one request outstanding.
//! Client supplies byte count, or RESET on link changes. Reply is WAIT,
//! a DHCP packet length, or a lease in seconds and network-order address.
pub const RENEW: u64 = 2049;
pub const REBIND: u64 = 2050;
pub const META: usize = 1600;
pub const SECOND: u64 = 1_000_000_000;
pub fn times(seconds: u32, t1: u32, t2: u32) -> (u64, u64, u64) {
    if seconds == u32::MAX {
        return (u64::MAX, u64::MAX, u64::MAX);
    }
    let end = seconds as u64 * SECOND;
    let a = if t1 == 0 { end / 2 } else { t1 as u64 * SECOND };
    let b = if t2 == 0 {
        end / 8 * 7
    } else {
        t2 as u64 * SECOND
    };
    if a < b && b < end {
        (a, b, end)
    } else {
        (end / 2, end / 8 * 7, end)
    }
}
pub fn retry(now: u64, boundary: u64) -> u64 {
    now.saturating_add(((boundary.saturating_sub(now)) / 2).max(60 * SECOND))
        .min(boundary)
}
pub const RESET: u64 = 2048;
pub const FRAME: usize = 16;
pub fn pack(ip: [u8; 4], seconds: u32) -> u64 {
    (seconds as u64) << 32 | u32::from_be_bytes(ip) as u64
}
pub fn unpack(v: u64) -> Option<([u8; 4], u32)> {
    let ip = (v as u32).to_be_bytes();
    let s = (v >> 32) as u32;
    (s >= 10 && (1..224).contains(&ip[0]) && ip[0] != 127).then_some((ip, s))
}
pub fn inbound(f: &[u8]) -> bool {
    f.len() >= 282 && f[12..15] == [8, 0, 69] && f[23] == 17 && f[34..38] == [0, 67, 0, 68]
}
pub fn outbound(f: &[u8], mac: [u8; 6], target: Option<([u8; 4], [u8; 4], [u8; 6])>) -> bool {
    let (src, dst, hw) = target.unwrap_or(([0; 4], [255; 4], [255; 6]));
    f.len() == 342
        && f[..6] == hw
        && f[6..12] == mac
        && f[12..16] == [8, 0, 69, 0]
        && f[16..18] == 328u16.to_be_bytes()
        && f[20..22] == [0, 0]
        && f[23] == 17
        && f[26..30] == src
        && f[30..34] == dst
        && f[54..58] == src
        && (target.is_none() || (f[284] == 3 && f[285..294] == [55, 6, 1, 3, 6, 51, 58, 59, 255]))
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
    assert!(outbound(&b, mac, None));
    assert!(!inbound(&b));
    b[37] = 80;
    assert!(!outbound(&b, mac, None));
    b[34..38].copy_from_slice(&[0, 67, 0, 68]);
    assert!(inbound(&b));
    for i in 0..282 {
        assert!(!inbound(&b[..i]));
        assert!(!outbound(&b[..i], mac, None))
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

#[cfg(test)]
#[test]
fn renewal() {
    assert_eq!(times(80, 0, 0), (40 * SECOND, 70 * SECOND, 80 * SECOND));
    assert_eq!(times(80, 79, 70), times(80, 0, 0));
    assert_eq!(times(80, 15, 0), (15 * SECOND, 70 * SECOND, 80 * SECOND));
    assert_eq!(retry(10 * SECOND, 20 * SECOND), 20 * SECOND);
    assert_eq!(retry(0, 200 * SECOND), 100 * SECOND);
    assert_eq!(times(u32::MAX, 0, 0).0, u64::MAX);
    let mut f = [0; 342];
    let mac = [2; 6];
    let peer = [4; 6];
    let o = crate::dhcp::Offer {
        ip: [10, 0, 0, 2],
        server: [10, 0, 0, 1],
        dns: [0; 4],
        seconds: 80,
        t1: 0,
        t2: 0,
        mask: [255, 255, 255, 0],
        gateway: [0; 4],
    };
    for b in [false, true] {
        crate::dhcp::renew(&mut f, mac, [2; 4], o, peer, b);
        assert_eq!(crate::dhcp::checksum(&f[14..34]), 0);
        let target = if b {
            (o.ip, [255; 4], [255; 6])
        } else {
            (o.ip, o.server, peer)
        };
        assert!(outbound(&f, mac, Some(target)));
        assert!(!outbound(&f, mac, None));
        f[54] = 99;
        assert!(!outbound(&f, mac, Some(target)));
    }
}
