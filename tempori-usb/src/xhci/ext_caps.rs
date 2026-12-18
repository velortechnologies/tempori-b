//! xHCI Supported Protocol extended capabilities (xHCI §7.2).
//!
//! The capability list tells which root ports speak USB2 and which speak USB3. Port numbers
//! are 1-based, as in `PORTSC`.

/// Extended capability ID of Supported Protocol.
const CAP_ID_PROTOCOL: u32 = 2;
/// Dword 1 of a Supported Protocol capability: the ASCII name `"USB "`.
const NAME_USB: u32 = u32::from_le_bytes(*b"USB ");
/// Walk bound against a corrupt list.
const MAX_CAPS: usize = 64;
/// Ranges kept. A controller lists one range per protocol revision.
const MAX_RANGES: usize = 4;

/// USB protocol generation of a root port.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Protocol {
    /// USB 2.x: low, full and high speed.
    Usb2,
    /// USB 3.x: SuperSpeed and above.
    Usb3,
}

/// Contiguous root ports that share one protocol.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PortRange {
    /// Protocol of every port in the range.
    pub protocol: Protocol,
    /// First 1-based port number.
    pub first: u8,
    /// Number of ports.
    pub count: u8,
}

impl PortRange {
    /// Last 1-based port number in the range.
    pub fn last(&self) -> u8 {
        self.first.saturating_add(self.count.saturating_sub(1))
    }

    fn contains(&self, port: u8) -> bool {
        port >= self.first && port <= self.last() && self.count != 0
    }
}

/// Protocol ranges read from the extended capability list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProtocolTable {
    ranges: [PortRange; MAX_RANGES],
    len: usize,
}

impl PortRange {
    /// Placeholder for unused table slots. Covers no port.
    const EMPTY: Self = Self {
        protocol: Protocol::Usb2,
        first: 0,
        count: 0,
    };
}

impl ProtocolTable {
    /// Walks the extended-capability list starting at `xecp` (byte offset from BAR0).
    ///
    /// `read` returns the dword at a BAR0 byte offset.
    pub fn parse(xecp: u64, read: impl Fn(u64) -> u32) -> Self {
        let mut table = Self {
            ranges: [PortRange::EMPTY; MAX_RANGES],
            len: 0,
        };
        let mut off = xecp;
        for _ in 0..MAX_CAPS {
            if off == 0 {
                break;
            }
            let dw0 = read(off);
            if dw0 & 0xff == CAP_ID_PROTOCOL && read(off + 4) == NAME_USB {
                let dw2 = read(off + 8);
                let protocol = match dw0 >> 24 {
                    2 => Some(Protocol::Usb2),
                    3 => Some(Protocol::Usb3),
                    _ => None,
                };
                if let Some(protocol) = protocol {
                    table.push(PortRange {
                        protocol,
                        first: (dw2 & 0xff) as u8,
                        count: ((dw2 >> 8) & 0xff) as u8,
                    });
                }
            }
            let next = u64::from((dw0 >> 8) & 0xff) * 4;
            if next == 0 {
                break;
            }
            off += next;
        }
        table
    }

    /// Protocol of 1-based `port`, if a range covers it.
    pub fn protocol_of(&self, port: u8) -> Option<Protocol> {
        self.ranges()
            .iter()
            .find(|r| r.contains(port))
            .map(|r| r.protocol)
    }

    /// Ranges in capability-list order.
    pub fn ranges(&self) -> &[PortRange] {
        &self.ranges[..self.len]
    }

    fn push(&mut self, range: PortRange) {
        if self.len < MAX_RANGES {
            self.ranges[self.len] = range;
            self.len += 1;
        }
    }
}

#[cfg(test)]
mod test {
    use super::{Protocol, ProtocolTable};

    /// Dword image of BAR0 with Supported Protocol caps at the given byte offsets.
    fn bar(caps: &[(u64, [u32; 4])]) -> impl Fn(u64) -> u32 + '_ {
        move |off| {
            caps.iter()
                .find_map(|(base, dw)| {
                    (off >= *base && off < base + 16).then(|| dw[((off - base) / 4) as usize])
                })
                .unwrap_or(0)
        }
    }

    const NAME: u32 = u32::from_le_bytes(*b"USB ");

    /// Layout read from `qemu-xhci`: the USB2 cap comes first in the list, but USB3 owns ports 1-4.
    #[test]
    fn qemu_layout_usb3_ports_first_in_numbering() {
        let caps = [
            (0x20, [0x0200_0402, NAME, 0x0000_0405, 0]),
            (0x30, [0x0300_0002, NAME, 0x0000_0401, 0]),
        ];

        let t = ProtocolTable::parse(0x20, bar(&caps));

        assert_eq!(t.protocol_of(1), Some(Protocol::Usb3));
        assert_eq!(t.protocol_of(4), Some(Protocol::Usb3));
        assert_eq!(t.protocol_of(5), Some(Protocol::Usb2));
        assert_eq!(t.protocol_of(8), Some(Protocol::Usb2));
        assert_eq!(t.protocol_of(9), None);
        assert_eq!(t.protocol_of(0), None);
    }

    #[test]
    fn usb2_ports_first_in_numbering() {
        let caps = [
            (0x20, [0x0200_0402, NAME, 0x0000_0201, 0]),
            (0x30, [0x0300_0002, NAME, 0x0000_0203, 0]),
        ];

        let t = ProtocolTable::parse(0x20, bar(&caps));

        assert_eq!(t.protocol_of(1), Some(Protocol::Usb2));
        assert_eq!(t.protocol_of(3), Some(Protocol::Usb3));
        assert_eq!(t.ranges().len(), 2);
    }

    #[test]
    fn non_protocol_caps_skipped() {
        // Legacy support cap (id 1) followed by an empty dword ends the walk without ranges.
        let caps = [(0x20, [0x0000_0101, 0, 0, 0])];

        let t = ProtocolTable::parse(0x20, bar(&caps));

        assert!(t.ranges().is_empty());
    }

    #[test]
    fn protocol_cap_with_wrong_name_ignored() {
        let caps = [(0x20, [0x0300_0002, 0x1234_5678, 0x0000_0401, 0])];

        let t = ProtocolTable::parse(0x20, bar(&caps));

        assert!(t.ranges().is_empty());
    }
}
