//! UDP over unfragmented IPv4. Borrow RX payload and encode directly into TX.
use super::{finish, sum};
pub const ECHO: u16 = 7007;
pub struct Datagram<'a> {
    pub src: u16,
    pub dst: u16,
    pub payload: &'a [u8],
}

// The one's complement sum is unchanged when the two IPs swap roles.
fn check(local: [u8; 4], peer: [u8; 4], data: &[u8]) -> u16 {
    finish(sum(&local) + sum(&peer) + 17 + data.len() as u32 + sum(data))
}
pub fn parse(local: [u8; 4], peer: [u8; 4], data: &[u8]) -> Option<Datagram<'_>> {
    if !(8..=1480).contains(&data.len())
        || u16::from_be_bytes([data[4], data[5]]) as usize != data.len()
        || (data[6..8] != [0, 0] && check(local, peer, data) != 0)
    {
        return None;
    }
    Some(Datagram {
        src: u16::from_be_bytes([data[0], data[1]]),
        dst: u16::from_be_bytes([data[2], data[3]]),
        payload: &data[8..],
    })
}
pub fn encode(local: [u8; 4], peer: [u8; 4], msg: Datagram<'_>, out: &mut [u8]) -> Option<usize> {
    if msg.payload.len() > 1472 || msg.dst == 0 {
        return None;
    }
    let n = 8 + msg.payload.len();
    let data = out.get_mut(..n)?;
    data[..2].copy_from_slice(&msg.src.to_be_bytes());
    data[2..4].copy_from_slice(&msg.dst.to_be_bytes());
    data[4..6].copy_from_slice(&(n as u16).to_be_bytes());
    data[6..8].fill(0);
    data[8..].copy_from_slice(msg.payload);
    let c = match check(local, peer, data) {
        0 => 0xffff,
        v => v,
    };
    data[6..8].copy_from_slice(&c.to_be_bytes());
    Some(n)
}
#[cfg(test)]
mod tests {
    use super::*;
    const PEER: [u8; 4] = [10, 0, 2, 2];
    fn packet(payload: &[u8]) -> Datagram<'_> {
        Datagram {
            src: 12345,
            dst: ECHO,
            payload,
        }
    }
    #[test]
    fn bounds() {
        let mut buf = [0; 1481];
        for i in 0..8 {
            assert!(parse([10, 0, 2, 15], PEER, &buf[..i]).is_none());
        }
        assert!(encode([10, 0, 2, 15], PEER, packet(&[0; 1473]), &mut buf).is_none());
        assert!(encode([10, 0, 2, 15], PEER, packet(&[0; 1472]), &mut buf[..1479]).is_none());
        assert_eq!(
            encode([10, 0, 2, 15], PEER, packet(&[1; 1472]), &mut buf),
            Some(1480)
        );
        assert_eq!(
            parse([10, 0, 2, 15], PEER, &buf[..1480])
                .unwrap()
                .payload
                .len(),
            1472
        );
        assert!(parse([10, 0, 2, 15], PEER, &buf).is_none());
    }
    #[test]
    fn pseudo_header_and_odd_payload() {
        let mut buf = [0; 11];
        encode([10, 0, 2, 15], PEER, packet(b"pi!"), &mut buf).unwrap();
        assert!(parse([10, 0, 2, 15], [10, 0, 2, 3], &buf).is_none());
        buf[10] ^= 1;
        assert!(parse([10, 0, 2, 15], PEER, &buf).is_none());
        buf[6..8].fill(0);
        assert!(parse([10, 0, 2, 15], PEER, &buf).is_some());
    }
    #[test]
    fn computed_zero_is_not_omitted() {
        let mut buf = [0; 10];
        encode([10, 0, 2, 15], PEER, packet(&[0, 0]), &mut buf).unwrap();
        let correction = [buf[6], buf[7]];
        encode([10, 0, 2, 15], PEER, packet(&correction), &mut buf).unwrap();
        assert_eq!(buf[6..8], [255, 255]);
        assert!(parse([10, 0, 2, 15], PEER, &buf).is_some());
    }
}
