#[allow(dead_code)]
pub fn index(args: &[u8], prefix: &[u8]) -> Option<u64> {
    match args.strip_prefix(prefix)? {
        [d] if d.is_ascii_digit() => Some((d - b'0') as u64),
        _ => None,
    }
}
#[allow(dead_code)]
pub fn group(args: &[u8]) -> Option<u64> {
    match args {
        b"net" | b"virtio-netd" | b"netd" | b"udpd" => Some(0),
        b"beacon" => Some(1),
        _ => None,
    }
}
