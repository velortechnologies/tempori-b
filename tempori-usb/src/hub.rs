//! USB Hub class types (USB 2.0 §11) — descriptors and port status bits.
//! `usbd` xHCI path uses these for GET_DESCRIPTOR / port feature control.

/// Hub class code in the interface descriptor (`bInterfaceClass`).
pub const CLASS_HUB: u8 = 0x09;

/// Hub descriptor type (`bDescriptorType` for GET_DESCRIPTOR).
pub const DESCRIPTOR_TYPE_HUB: u8 = 0x29;

/// Standard hub request codes used with class interface / other recipients.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum HubRequest {
    GetStatus = 0,
    ClearFeature = 1,
    SetFeature = 3,
    GetDescriptor = 6,
    SetDescriptor = 7,
    ClearTtBuffer = 8,
    ResetTt = 9,
    GetTtState = 10,
    StopTt = 11,
}

/// Port feature selectors (USB 2.0 Table 11-17).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
pub enum PortFeature {
    Connection = 0,
    Enable = 1,
    Suspend = 2,
    OverCurrent = 3,
    Reset = 4,
    Power = 8,
    LowSpeed = 9,
    /// Change bits start at 16.
    CConnection = 16,
    CEnable = 17,
    CSuspend = 18,
    COverCurrent = 19,
    CReset = 20,
}

/// Fixed-length prefix of a hub descriptor (variable DeviceRemovable /
/// PortPwrCtrlMask bytes follow `b_nbr_ports`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C)]
pub struct HubDescriptor {
    pub b_desc_length: u8,
    pub b_descriptor_type: u8,
    pub b_nbr_ports: u8,
    pub w_hub_characteristics: u16,
    pub b_pwr_on_2_pwr_good: u8,
    pub b_hub_contr_current: u8,
}

impl HubDescriptor {
    /// Minimum size of the fixed fields (before DeviceRemovable bitmap).
    pub const FIXED_LEN: usize = 7;

    pub fn decode_fixed(b: &[u8]) -> Result<Self, u64> {
        if b.len() < Self::FIXED_LEN {
            return Err(5);
        }
        let ty = b[1];
        if ty != DESCRIPTOR_TYPE_HUB {
            return Err(5);
        }
        Ok(Self {
            b_desc_length: b[0],
            b_descriptor_type: ty,
            b_nbr_ports: b[2],
            w_hub_characteristics: u16::from_le_bytes([b[3], b[4]]),
            b_pwr_on_2_pwr_good: b[5],
            b_hub_contr_current: b[6],
        })
    }
}

/// `wPortStatus` bits (USB 2.0 Table 11-21).
pub mod port_status {
    pub const CONNECTION: u16 = 1 << 0;
    pub const ENABLE: u16 = 1 << 1;
    pub const SUSPEND: u16 = 1 << 2;
    pub const OVER_CURRENT: u16 = 1 << 3;
    pub const RESET: u16 = 1 << 4;
    pub const POWER: u16 = 1 << 8;
    pub const LOW_SPEED: u16 = 1 << 9;
    pub const HIGH_SPEED: u16 = 1 << 10;
    pub const TEST: u16 = 1 << 11;
    pub const INDICATOR: u16 = 1 << 12;
}

/// `wPortChange` bits (USB 2.0 Table 11-22).
pub mod port_change {
    pub const C_CONNECTION: u16 = 1 << 0;
    pub const C_ENABLE: u16 = 1 << 1;
    pub const C_SUSPEND: u16 = 1 << 2;
    pub const C_OVER_CURRENT: u16 = 1 << 3;
    pub const C_RESET: u16 = 1 << 4;
}

/// Decoded GET_STATUS response for a hub port (4 bytes).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PortStatus {
    pub w_port_status: u16,
    pub w_port_change: u16,
}

impl PortStatus {
    pub const LEN: usize = 4;

    pub fn decode(b: &[u8; Self::LEN]) -> Self {
        Self {
            w_port_status: u16::from_le_bytes([b[0], b[1]]),
            w_port_change: u16::from_le_bytes([b[2], b[3]]),
        }
    }

    pub fn connected(&self) -> bool {
        self.w_port_status & port_status::CONNECTION != 0
    }

    pub fn enabled(&self) -> bool {
        self.w_port_status & port_status::ENABLE != 0
    }

    pub fn connection_changed(&self) -> bool {
        self.w_port_change & port_change::C_CONNECTION != 0
    }

    pub fn reset_changed(&self) -> bool {
        self.w_port_change & port_change::C_RESET != 0
    }

    /// Features to clear so that the hub stops reporting this change.
    pub fn change_features(&self) -> impl Iterator<Item = PortFeature> + use<> {
        let change = self.w_port_change;
        [
            (port_change::C_CONNECTION, PortFeature::CConnection),
            (port_change::C_ENABLE, PortFeature::CEnable),
            (port_change::C_SUSPEND, PortFeature::CSuspend),
            (port_change::C_OVER_CURRENT, PortFeature::COverCurrent),
            (port_change::C_RESET, PortFeature::CReset),
        ]
        .into_iter()
        .filter_map(move |(bit, feature)| (change & bit != 0).then_some(feature))
    }

    pub fn powered(&self) -> bool {
        self.w_port_status & port_status::POWER != 0
    }

    /// xHCI Slot Context Speed field for a device on this hub port.
    pub fn xhci_speed(&self) -> u32 {
        if self.w_port_status & port_status::LOW_SPEED != 0 {
            2
        } else if self.w_port_status & port_status::HIGH_SPEED != 0 {
            3
        } else {
            1 // Full-speed
        }
    }
}

/// Byte count of the status change report: bit 0 is the hub, bit `n` is port `n`
/// (USB 2.0 §11.12.4).
pub const fn status_change_len(ports: u8) -> usize {
    ports as usize / 8 + 1
}

/// Builds the xHCI Slot Context route string for a hub port path (xHCI §8.9).
///
/// `path` lists hub port numbers from the root hub downward, excluding the root port. Returns
/// [`None`] for a depth above 5 or a port outside `1..=15`.
pub fn route_string(path: &[u8]) -> Option<u32> {
    if path.len() > 5 {
        return None;
    }
    path.iter()
        .enumerate()
        .try_fold(0u32, |acc, (tier, &port)| {
            (1..=15)
                .contains(&port)
                .then(|| acc | (u32::from(port) << (4 * tier)))
        })
}

#[cfg(test)]
mod test {
    use super::{
        CLASS_HUB, DESCRIPTOR_TYPE_HUB, HubDescriptor, HubRequest, PortFeature, PortStatus,
        port_change, port_status, route_string, status_change_len,
    };

    #[test]
    fn hub_descriptor_fixed_decode() {
        // Example: 4-port hub, compound, 50 mA, 100 ms power-on.
        let raw = [0x09, DESCRIPTOR_TYPE_HUB, 0x04, 0x09, 0x00, 0x32, 0x32];
        let d = HubDescriptor::decode_fixed(&raw).unwrap();
        assert_eq!(d.b_nbr_ports, 4);
        assert_eq!(d.w_hub_characteristics, 0x0009);
        assert_eq!(d.b_pwr_on_2_pwr_good, 0x32);
        assert_eq!(HubDescriptor::decode_fixed(&[0; 3]), Err(5));
        let mut bad = raw;
        bad[1] = 0x01;
        assert_eq!(HubDescriptor::decode_fixed(&bad), Err(5));
    }

    #[test]
    fn port_status_bits() {
        let mut b = [0u8; PortStatus::LEN];
        b[0..2].copy_from_slice(
            &(port_status::CONNECTION | port_status::ENABLE | port_status::POWER).to_le_bytes(),
        );
        b[2..4].copy_from_slice(&port_change::C_CONNECTION.to_le_bytes());
        let s = PortStatus::decode(&b);
        assert!(s.connected());
        assert!(s.enabled());
        assert!(s.connection_changed());
        assert_eq!(s.w_port_status & port_status::HIGH_SPEED, 0);
    }

    #[test]
    fn hub_class_constants() {
        assert_eq!(CLASS_HUB, 0x09);
        assert_eq!(DESCRIPTOR_TYPE_HUB, 0x29);
        assert_eq!(PortFeature::Power as u16, 8);
        assert_eq!(PortFeature::CConnection as u16, 16);
        assert_eq!(HubRequest::GetStatus as u8, 0);
    }

    #[test]
    fn route_string_nibbles_per_tier() {
        assert_eq!(route_string(&[]), Some(0));
        assert_eq!(route_string(&[1]), Some(0x1));
        assert_eq!(route_string(&[3, 2]), Some(0x23));
        assert_eq!(route_string(&[1, 2, 3, 4, 5]), Some(0x54321));
    }

    #[test]
    fn route_string_rejects_bad_path() {
        assert_eq!(route_string(&[0]), None);
        assert_eq!(route_string(&[16]), None);
        assert_eq!(route_string(&[1, 1, 1, 1, 1, 1]), None);
    }

    #[test]
    fn status_change_report_covers_the_hub_and_every_port() {
        assert_eq!([1, 7, 8, 15].map(status_change_len), [1, 1, 2, 2]);
    }

    #[test]
    fn change_features_match_the_change_bits() {
        let st = PortStatus::decode(&[0, 0, 0b1_0011, 0]);

        assert!(st.change_features().eq([
            PortFeature::CConnection,
            PortFeature::CEnable,
            PortFeature::CReset,
        ]));
        assert_eq!(
            PortStatus::decode(&[3, 1, 0, 0]).change_features().count(),
            0
        );
    }
}
