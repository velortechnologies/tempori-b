//! DWC2 (Synopsys DesignWare USB 2.0 OTG) host backend stub for BCM283x /
//! QEMU `raspi3ap`. No real channel programming yet.
//!
//! `Device::Usb0` + `UsbHost::bind` exist (see `docs/usb-leases.md`). Live
//! mediated MMIO / IRQ for this fixed window and host-channel programming
//! remain TODO — see `docs/usb-usbd.md`.

use tempori::usb::hc::{
    Completion, DeviceAddress, Endpoint, HostController, PortId, SetupPacket,
};

/// BCM2835/2836/2837 (and Zero 2 W / QEMU raspi3*) USB DWC2 register base.
pub const MMIO_BASE: usize = 0x3f98_0000;

/// Stub host controller. Does not touch hardware until channels are wired.
pub struct Dwc2 {
    pub mmio_base: usize,
}

impl Dwc2 {
    pub const fn new() -> Self {
        Self {
            mmio_base: MMIO_BASE,
        }
    }
}

impl Default for Dwc2 {
    fn default() -> Self {
        Self::new()
    }
}

impl HostController for Dwc2 {
    fn port_reset(&mut self, _port: PortId) -> Result<(), u64> {
        // TODO(dwc2): program HPRT0 (port reset / enable) and wait for connect.
        Err(8) // denied / not ready — no Driver SDK grant yet
    }

    fn control(
        &mut self,
        _addr: DeviceAddress,
        _setup: &SetupPacket,
        _data: &mut [u8],
    ) -> Result<Completion, u64> {
        // TODO(dwc2): allocate a host channel, SETUP + DATA + STATUS stages.
        Err(8)
    }

    fn bulk_in(&mut self, _ep: Endpoint, _buf: &mut [u8]) -> Result<Completion, u64> {
        // TODO(dwc2): host channel bulk IN; complete on channel halt / XferCompl.
        Err(8)
    }

    fn bulk_out(&mut self, _ep: Endpoint, _buf: &[u8]) -> Result<Completion, u64> {
        // TODO(dwc2): host channel bulk OUT; respect MPS and multi-packet.
        Err(8)
    }
}
