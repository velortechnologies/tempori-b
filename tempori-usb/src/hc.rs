//! USB Host Controller API — shared contract for `dwc2` | `xhci` backends.
//! No MMIO or IRQ here; backends map hardware onto these operations.

/// bmRequestType data direction bit (D7).
pub const DIR_HOST_TO_DEVICE: u8 = 0x00;
pub const DIR_DEVICE_TO_HOST: u8 = 0x80;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Speed {
    Low,
    Full,
    High,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PortId(pub u8);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DeviceAddress(pub u8);

/// Endpoint address on a device (number + direction).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Endpoint {
    pub addr: DeviceAddress,
    /// Endpoint number 0..=15 (EP0 is always 0).
    pub number: u8,
    pub dir_in: bool,
}

impl Endpoint {
    pub const fn ep0(addr: DeviceAddress) -> Self {
        Self {
            addr,
            number: 0,
            dir_in: false,
        }
    }
}

/// 8-byte USB setup packet for control transfers (USB 2.0 §9.3).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C)]
pub struct SetupPacket {
    pub bm_request_type: u8,
    pub b_request: u8,
    pub w_value: u16,
    pub w_index: u16,
    pub w_length: u16,
}

impl SetupPacket {
    pub fn encode(self) -> [u8; 8] {
        let mut b = [0u8; 8];
        b[0] = self.bm_request_type;
        b[1] = self.b_request;
        b[2..4].copy_from_slice(&self.w_value.to_le_bytes());
        b[4..6].copy_from_slice(&self.w_index.to_le_bytes());
        b[6..8].copy_from_slice(&self.w_length.to_le_bytes());
        b
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransferStatus {
    Ok,
    Stall,
    Nak,
    Timeout,
    Babble,
    /// Backend or protocol error; see backend logs / Err codes.
    Error,
}

/// Data packet id that a bulk endpoint expects next. The device toggles it on every packet.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DataToggle {
    Data0,
    Data1,
}

impl DataToggle {
    /// Toggle after `packets` more packets.
    pub fn after(self, packets: u32) -> Self {
        match (self, packets % 2) {
            (toggle, 0) => toggle,
            (Self::Data0, _) => Self::Data1,
            (Self::Data1, _) => Self::Data0,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Completion {
    pub status: TransferStatus,
    pub actual_len: usize,
}

/// Host-side controller operations used by `usbd` (enum, hub, class traffic).
///
/// Implementations must not allocate. Callers own DMA-capable buffers; the
/// backend schedules the transfer and returns a [`Completion`].
pub trait HostController {
    /// Reset the given root (or hub) port and wait until it is enabled.
    fn port_reset(&mut self, port: PortId) -> Result<(), u64>;

    /// EP0 control transfer: SETUP + optional DATA + STATUS.
    ///
    /// `data` is the DATA stage buffer (IN or OUT per `setup.bm_request_type`).
    /// Length is `setup.w_length` (truncated to `data.len()` by the caller).
    fn control(
        &mut self,
        addr: DeviceAddress,
        setup: &SetupPacket,
        data: &mut [u8],
    ) -> Result<Completion, u64>;

    /// Bulk IN on a non-zero endpoint.
    fn bulk_in(&mut self, ep: Endpoint, buf: &mut [u8]) -> Result<Completion, u64>;

    /// Bulk OUT on a non-zero endpoint.
    fn bulk_out(&mut self, ep: Endpoint, buf: &[u8]) -> Result<Completion, u64>;
}

#[cfg(test)]
mod test {
    use super::DataToggle;

    #[test]
    fn toggle_flips_once_per_packet() {
        let after = |packets| DataToggle::Data0.after(packets);

        assert_eq!(after(0), DataToggle::Data0);
        assert_eq!(after(1), DataToggle::Data1);
        assert_eq!(after(2), DataToggle::Data0);
        assert_eq!(after(6), DataToggle::Data0);
        assert_eq!(DataToggle::Data1.after(1), DataToggle::Data0);
        assert_eq!(DataToggle::Data1.after(2), DataToggle::Data1);
    }
}
