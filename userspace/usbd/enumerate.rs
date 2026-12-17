//! Backend-independent enumeration steps over [`HostController`].

use tempori_usb::descriptor::{self, DeviceDescriptor};
use tempori_usb::hc::{DIR_DEVICE_TO_HOST, DeviceAddress, HostController, SetupPacket};

const REQ_GET_DESCRIPTOR: u8 = 6;

/// Largest configuration descriptor the control buffers hold.
pub const CONFIG_BUF_LEN: usize = 512;

/// Reads the device descriptor prefix and returns the EP0 maximum packet size.
pub fn read_ep0_max_packet<H: HostController>(hc: &mut H, addr: DeviceAddress) -> Result<u16, u64> {
    let mut prefix = [0u8; 8];
    get_descriptor(hc, addr, descriptor::DT_DEVICE, &mut prefix)?;
    descriptor::ep0_max_packet(&prefix).map_err(|_| 6)
}

/// Reads the full device descriptor.
pub fn read_device<H: HostController>(
    hc: &mut H,
    addr: DeviceAddress,
) -> Result<DeviceDescriptor, u64> {
    let mut raw = [0u8; 18];
    get_descriptor(hc, addr, descriptor::DT_DEVICE, &mut raw)?;
    DeviceDescriptor::try_from(&raw[..]).map_err(|_| 6)
}

/// Reads configuration 0 into `buf` (header first, then `wTotalLength` bytes).
///
/// Returns the byte count. Rejects a configuration larger than `buf`.
pub fn read_config<H: HostController>(
    hc: &mut H,
    addr: DeviceAddress,
    buf: &mut [u8; CONFIG_BUF_LEN],
) -> Result<usize, u64> {
    get_descriptor(hc, addr, descriptor::DT_CONFIG, &mut buf[..9])?;
    let total = usize::from(descriptor::config_total_len(&buf[..9]).map_err(|_| 6u64)?);
    if total > buf.len() {
        tempori::write(b"usbd: config descriptor too large\n");
        return Err(3);
    }
    get_descriptor(hc, addr, descriptor::DT_CONFIG, &mut buf[..total])?;
    Ok(total)
}

fn get_descriptor<H: HostController>(
    hc: &mut H,
    addr: DeviceAddress,
    ty: u8,
    buf: &mut [u8],
) -> Result<(), u64> {
    let setup = SetupPacket {
        bm_request_type: DIR_DEVICE_TO_HOST,
        b_request: REQ_GET_DESCRIPTOR,
        w_value: u16::from(ty) << 8,
        w_index: 0,
        w_length: buf.len() as u16,
    };
    hc.control(addr, &setup, buf)?;
    Ok(())
}
