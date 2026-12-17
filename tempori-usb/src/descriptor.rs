//! USB descriptor parsing: device header and the configuration tree.
//!
//! Pure functions over byte slices. The caller reads the descriptors from the device.

/// Device descriptor type (USB 2.0 §9.4, Table 9-5).
pub const DT_DEVICE: u8 = 1;
/// Configuration descriptor type.
pub const DT_CONFIG: u8 = 2;
/// Interface descriptor type.
pub const DT_INTERFACE: u8 = 4;
/// Endpoint descriptor type.
pub const DT_ENDPOINT: u8 = 5;
/// SuperSpeed endpoint companion descriptor type (USB 3.2 §9.6.7).
pub const DT_SS_EP_COMPANION: u8 = 0x30;

const CLASS_MSD: u8 = 0x08;
const SUBCLASS_SCSI: u8 = 0x06;
const PROTOCOL_BOT: u8 = 0x50;
const CLASS_HUB: u8 = 0x09;
const CONFIG_HEADER_LEN: usize = 9;
const DEVICE_LEN: usize = 18;
const INTERFACE_LEN: usize = 9;
const ENDPOINT_LEN: usize = 7;
const COMPANION_LEN: usize = 6;

/// Possible errors returned by descriptor parsing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// Buffer ends before the descriptor does, or a descriptor length is invalid.
    Truncated,
    /// Descriptor type byte is not the expected one.
    BadType,
    /// No interface with class 08h, subclass 06h and protocol 50h exists.
    NoBulkOnly,
    /// The matched interface lacks a required endpoint.
    NoEndpoints,
    /// No hub-class interface exists.
    NoHub,
}

/// Endpoint transfer direction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    /// Host to device.
    Out,
    /// Device to host.
    In,
}

/// Endpoint transfer type (`bmAttributes` bits 1:0).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransferType {
    /// Control endpoint.
    Control,
    /// Isochronous endpoint.
    Isochronous,
    /// Bulk endpoint.
    Bulk,
    /// Interrupt endpoint.
    Interrupt,
}

impl From<u8> for TransferType {
    fn from(attributes: u8) -> Self {
        match attributes & 0x3 {
            0 => Self::Control,
            1 => Self::Isochronous,
            2 => Self::Bulk,
            _ => Self::Interrupt,
        }
    }
}

/// Fields of the device descriptor that the host needs for enumeration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DeviceDescriptor {
    /// USB specification release in BCD.
    pub usb_bcd: u16,
    /// Device class code.
    pub class: u8,
    /// Decoded EP0 maximum packet size in bytes.
    pub max_packet0: u16,
    /// Number of configurations.
    pub num_configurations: u8,
}

impl TryFrom<&[u8]> for DeviceDescriptor {
    type Error = Error;

    fn try_from(bytes: &[u8]) -> Result<Self, Error> {
        let max_packet0 = ep0_max_packet(bytes)?;
        if bytes.len() < DEVICE_LEN || usize::from(bytes[0]) < DEVICE_LEN {
            return Err(Error::Truncated);
        }
        let usb_bcd = u16::from_le_bytes([bytes[2], bytes[3]]);
        Ok(Self {
            usb_bcd,
            class: bytes[4],
            max_packet0,
            num_configurations: bytes[17],
        })
    }
}

/// Decodes the EP0 maximum packet size from the first 8 bytes of a device descriptor.
///
/// A host reads this prefix first, before it knows the EP0 packet size. USB 3.x devices encode
/// `bMaxPacketSize0` as a power of two (USB 3.2 §9.6.1).
pub fn ep0_max_packet(prefix: &[u8]) -> Result<u16, Error> {
    let [_, ty, bcd_lo, bcd_hi, _, _, _, mps0, ..] = *prefix else {
        return Err(Error::Truncated);
    };
    if ty != DT_DEVICE {
        return Err(Error::BadType);
    }
    Ok(if u16::from_le_bytes([bcd_lo, bcd_hi]) >= 0x0300 {
        1u16.checked_shl(u32::from(mps0)).unwrap_or(0)
    } else {
        u16::from(mps0)
    })
}

/// One endpoint descriptor, with the SuperSpeed companion burst when present.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Endpoint {
    /// `bEndpointAddress` including the direction bit.
    pub address: u8,
    /// Endpoint number 0..=15.
    pub number: u8,
    /// Transfer direction.
    pub direction: Direction,
    /// Transfer type.
    pub kind: TransferType,
    /// `wMaxPacketSize` bits 10:0.
    pub max_packet: u16,
    /// `bInterval`.
    pub interval: u8,
    /// `bMaxBurst` from the companion descriptor, else 0.
    pub max_burst: u8,
}

impl Endpoint {
    fn parse(d: &[u8]) -> Result<Self, Error> {
        let [_, _, address, attributes, mps_lo, mps_hi, interval, ..] = *d else {
            return Err(Error::Truncated);
        };
        Ok(Self {
            address,
            number: address & 0x0f,
            direction: if address & 0x80 != 0 {
                Direction::In
            } else {
                Direction::Out
            },
            kind: TransferType::from(attributes),
            max_packet: u16::from_le_bytes([mps_lo, mps_hi]) & 0x07ff,
            interval,
            max_burst: 0,
        })
    }
}

/// Mass-storage Bulk-Only interface with its two bulk endpoints.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MsdInterface {
    /// `bConfigurationValue` to pass to SET_CONFIGURATION.
    pub config_value: u8,
    /// `bInterfaceNumber`.
    pub interface: u8,
    /// Bulk IN endpoint.
    pub bulk_in: Endpoint,
    /// Bulk OUT endpoint.
    pub bulk_out: Endpoint,
}

/// Hub interface with its interrupt status endpoint.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HubInterface {
    /// `bConfigurationValue` to pass to SET_CONFIGURATION.
    pub config_value: u8,
    /// `bInterfaceNumber`.
    pub interface: u8,
    /// Interrupt IN status-change endpoint.
    pub status_in: Endpoint,
}

/// Reads `wTotalLength` from the 9-byte configuration header.
pub fn config_total_len(header: &[u8]) -> Result<u16, Error> {
    let [len, ty, lo, hi, ..] = *header else {
        return Err(Error::Truncated);
    };
    if header.len() < CONFIG_HEADER_LEN || usize::from(len) < CONFIG_HEADER_LEN {
        return Err(Error::Truncated);
    }
    if ty != DT_CONFIG {
        return Err(Error::BadType);
    }
    Ok(u16::from_le_bytes([lo, hi]))
}

/// Descriptors of a complete configuration, after the 9-byte header.
struct Walk<'a> {
    rest: &'a [u8],
    failed: bool,
}

impl<'a> Iterator for Walk<'a> {
    type Item = Result<&'a [u8], Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.rest.is_empty() || self.failed {
            return None;
        }
        let len = usize::from(self.rest[0]);
        if len < 2 || len > self.rest.len() {
            self.failed = true;
            return Some(Err(Error::Truncated));
        }
        let (desc, rest) = self.rest.split_at(len);
        self.rest = rest;
        Some(Ok(desc))
    }
}

/// Validates the header and returns `(config_value, descriptors after the header)`.
fn open(config: &[u8]) -> Result<(u8, Walk<'_>), Error> {
    let total = usize::from(config_total_len(config)?);
    if total < CONFIG_HEADER_LEN || config.len() < total {
        return Err(Error::Truncated);
    }
    Ok((
        config[5],
        Walk {
            rest: &config[usize::from(config[0])..total],
            failed: false,
        },
    ))
}

/// Which endpoint a following SuperSpeed companion belongs to.
#[derive(Clone, Copy, PartialEq)]
enum Last {
    None,
    In,
    Out,
}

/// Finds the first Bulk-Only mass-storage interface and its bulk endpoints.
pub fn find_msd_bot(config: &[u8]) -> Result<MsdInterface, Error> {
    let (config_value, walk) = open(config)?;
    let mut interface = None;
    let mut in_iface = false;
    let mut bulk_in: Option<Endpoint> = None;
    let mut bulk_out: Option<Endpoint> = None;
    let mut last = Last::None;
    for desc in walk {
        let desc = desc?;
        match desc[1] {
            DT_INTERFACE => {
                if interface.is_some() {
                    break;
                }
                if desc.len() < INTERFACE_LEN {
                    return Err(Error::Truncated);
                }
                if desc[3] == 0
                    && desc[5] == CLASS_MSD
                    && desc[6] == SUBCLASS_SCSI
                    && desc[7] == PROTOCOL_BOT
                {
                    interface = Some(desc[2]);
                    in_iface = true;
                }
            }
            DT_ENDPOINT if in_iface => {
                if desc.len() < ENDPOINT_LEN {
                    return Err(Error::Truncated);
                }
                let ep = Endpoint::parse(desc)?;
                last = Last::None;
                if ep.kind == TransferType::Bulk {
                    match ep.direction {
                        Direction::In if bulk_in.is_none() => {
                            bulk_in = Some(ep);
                            last = Last::In;
                        }
                        Direction::Out if bulk_out.is_none() => {
                            bulk_out = Some(ep);
                            last = Last::Out;
                        }
                        _ => {}
                    }
                }
            }
            DT_SS_EP_COMPANION if in_iface => {
                if desc.len() < COMPANION_LEN {
                    return Err(Error::Truncated);
                }
                let slot = match last {
                    Last::In => bulk_in.as_mut(),
                    Last::Out => bulk_out.as_mut(),
                    Last::None => None,
                };
                if let Some(ep) = slot {
                    ep.max_burst = desc[2];
                }
                last = Last::None;
            }
            _ => {}
        }
    }
    let interface = interface.ok_or(Error::NoBulkOnly)?;
    match (bulk_in, bulk_out) {
        (Some(bulk_in), Some(bulk_out)) => Ok(MsdInterface {
            config_value,
            interface,
            bulk_in,
            bulk_out,
        }),
        _ => Err(Error::NoEndpoints),
    }
}

/// Finds the first hub-class interface and its interrupt status endpoint.
pub fn find_hub(config: &[u8]) -> Result<HubInterface, Error> {
    let (config_value, walk) = open(config)?;
    let mut interface = None;
    let mut in_iface = false;
    let mut status_in = None;
    for desc in walk {
        let desc = desc?;
        match desc[1] {
            DT_INTERFACE => {
                if interface.is_some() {
                    break;
                }
                if desc.len() < INTERFACE_LEN {
                    return Err(Error::Truncated);
                }
                if desc[3] == 0 && desc[5] == CLASS_HUB {
                    interface = Some(desc[2]);
                    in_iface = true;
                }
            }
            DT_ENDPOINT if in_iface => {
                if desc.len() < ENDPOINT_LEN {
                    return Err(Error::Truncated);
                }
                let ep = Endpoint::parse(desc)?;
                if status_in.is_none()
                    && ep.kind == TransferType::Interrupt
                    && ep.direction == Direction::In
                {
                    status_in = Some(ep);
                }
            }
            _ => {}
        }
    }
    let interface = interface.ok_or(Error::NoHub)?;
    Ok(HubInterface {
        config_value,
        interface,
        status_in: status_in.ok_or(Error::NoEndpoints)?,
    })
}

#[cfg(test)]
mod test {
    use super::{
        DeviceDescriptor, Direction, Error, TransferType, config_total_len, ep0_max_packet,
        find_hub, find_msd_bot,
    };

    /// QEMU `usb-storage` high-speed configuration: EP1 IN, EP2 OUT, 512-byte bulk.
    const QEMU_MSD_HS: [u8; 32] = [
        9, 2, 32, 0, 1, 1, 0, 0xc0, 50, //
        9, 4, 0, 0, 2, 0x08, 0x06, 0x50, 0, //
        7, 5, 0x81, 2, 0x00, 0x02, 0, //
        7, 5, 0x02, 2, 0x00, 0x02, 0,
    ];

    /// Same interface with a reversed layout: EP1 OUT, EP2 IN, 64-byte bulk, config 2.
    const REVERSED_FS: [u8; 32] = [
        9, 2, 32, 0, 1, 2, 0, 0x80, 50, //
        9, 4, 0, 0, 2, 0x08, 0x06, 0x50, 0, //
        7, 5, 0x01, 2, 0x40, 0x00, 0, //
        7, 5, 0x82, 2, 0x40, 0x00, 0,
    ];

    /// Composite: HID interface first, then BOT on interface 1.
    const COMPOSITE: [u8; 48] = [
        9, 2, 48, 0, 2, 1, 0, 0x80, 50, //
        9, 4, 0, 0, 1, 0x03, 0x01, 0x01, 0, //
        7, 5, 0x83, 3, 0x08, 0x00, 10, //
        9, 4, 1, 0, 2, 0x08, 0x06, 0x50, 0, //
        7, 5, 0x84, 2, 0x00, 0x02, 0, //
        7, 5, 0x05, 2, 0x00, 0x02, 0,
    ];

    /// SuperSpeed BOT with endpoint companions (bMaxBurst = 15).
    const QEMU_MSD_SS: [u8; 44] = [
        9, 2, 44, 0, 1, 1, 0, 0xc0, 50, //
        9, 4, 0, 0, 2, 0x08, 0x06, 0x50, 0, //
        7, 5, 0x81, 2, 0x00, 0x04, 0, //
        6, 0x30, 15, 0, 0, 0, //
        7, 5, 0x02, 2, 0x00, 0x04, 0, //
        6, 0x30, 15, 0, 0, 0,
    ];

    #[test]
    fn qemu_hs_layout_parsed() {
        let msd = find_msd_bot(&QEMU_MSD_HS).unwrap();

        assert_eq!(msd.config_value, 1);
        assert_eq!(msd.interface, 0);
        assert_eq!((msd.bulk_in.number, msd.bulk_in.max_packet), (1, 512));
        assert_eq!((msd.bulk_out.number, msd.bulk_out.max_packet), (2, 512));
        assert_eq!(msd.bulk_in.direction, Direction::In);
        assert_eq!(msd.bulk_in.kind, TransferType::Bulk);
    }

    #[test]
    fn reversed_layout_parsed() {
        let msd = find_msd_bot(&REVERSED_FS).unwrap();

        assert_eq!(msd.config_value, 2);
        assert_eq!((msd.bulk_in.number, msd.bulk_in.address), (2, 0x82));
        assert_eq!((msd.bulk_out.number, msd.bulk_out.address), (1, 0x01));
        assert_eq!(msd.bulk_in.max_packet, 64);
    }

    #[test]
    fn composite_skips_hid_interface() {
        let msd = find_msd_bot(&COMPOSITE).unwrap();

        assert_eq!(msd.interface, 1);
        assert_eq!(msd.bulk_in.number, 4);
        assert_eq!(msd.bulk_out.number, 5);
    }

    #[test]
    fn ss_companion_sets_max_burst() {
        let msd = find_msd_bot(&QEMU_MSD_SS).unwrap();

        assert_eq!(msd.bulk_in.max_packet, 1024);
        assert_eq!(msd.bulk_in.max_burst, 15);
    }

    #[test]
    fn uas_only_device_rejected() {
        let mut uas = QEMU_MSD_HS;
        uas[16] = 0x62;

        assert_eq!(find_msd_bot(&uas), Err(Error::NoBulkOnly));
    }

    #[test]
    fn truncated_config_rejected() {
        assert_eq!(find_msd_bot(&QEMU_MSD_HS[..20]), Err(Error::Truncated));
        assert_eq!(config_total_len(&QEMU_MSD_HS[..4]), Err(Error::Truncated));
        assert_eq!(config_total_len(&QEMU_MSD_HS[..9]), Ok(32));
    }

    #[test]
    fn hub_status_endpoint_found() {
        let hub = [
            9, 2, 25, 0, 1, 1, 0, 0xe0, 0, //
            9, 4, 0, 0, 1, 0x09, 0, 0, 0, //
            7, 5, 0x81, 3, 0x01, 0x00, 12,
        ];

        let h = find_hub(&hub).unwrap();

        assert_eq!(h.status_in.kind, TransferType::Interrupt);
        assert_eq!(h.status_in.number, 1);
    }

    #[test]
    fn device_descriptor_mps0_by_version() {
        let hs = [
            18, 1, 0x00, 0x02, 0, 0, 0, 64, 0x46, 0x46, 0x01, 0x00, 0, 0, 1, 2, 3, 1,
        ];
        let mut ss = hs;
        ss[2..4].copy_from_slice(&0x0300u16.to_le_bytes());
        ss[7] = 9;

        assert_eq!(DeviceDescriptor::try_from(&hs[..]).unwrap().max_packet0, 64);
        assert_eq!(
            DeviceDescriptor::try_from(&ss[..]).unwrap().max_packet0,
            512
        );
        assert_eq!(
            DeviceDescriptor::try_from(&hs[..8]).unwrap_err(),
            Error::Truncated,
        );
    }

    #[test]
    fn ep0_prefix_decoded_from_eight_bytes() {
        let hs = [18, 1, 0x00, 0x02, 0, 0, 0, 64];

        assert_eq!(ep0_max_packet(&hs), Ok(64));
        assert_eq!(ep0_max_packet(&hs[..7]), Err(Error::Truncated));
    }
}
