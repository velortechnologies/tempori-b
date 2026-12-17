//! xHCI host backend stub (qemu-xhci / VL805 path). Parallel to [`super::dwc2`].
//!
//! Rings, Event Ring, and doorbell programming are intentionally not here yet —
//! see TODOs below and `docs/usb-usbd.md`. Cap/opreg layout lives with the
//! lease/MMIO work (`docs/usb-leases.md`).

use tempori::usb::hc::{
    Completion, DeviceAddress, Endpoint, HostController, PortId, SetupPacket,
};

/// Placeholder until BAR0 is mapped via the Driver SDK window.
pub const MMIO_BASE_UNMAPPED: usize = 0;

/// Stub host controller for [`UsbBackend::XhciPci`](tempori::driver::UsbBackend).
/// Does not program hardware until command / transfer / event rings land.
pub struct Xhci {
    pub mmio_base: usize,
}

impl Xhci {
    pub const fn new() -> Self {
        Self {
            mmio_base: MMIO_BASE_UNMAPPED,
        }
    }
}

impl Default for Xhci {
    fn default() -> Self {
        Self::new()
    }
}

impl HostController for Xhci {
    fn port_reset(&mut self, _port: PortId) -> Result<(), u64> {
        // TODO(xhci): PORTSC PR + wait for PED; root hub port via op regs.
        Err(8) // denied / not ready — no live BAR / rings
    }

    fn control(
        &mut self,
        _addr: DeviceAddress,
        _setup: &SetupPacket,
        _data: &mut [u8],
    ) -> Result<Completion, u64> {
        // TODO(xhci): enqueue Setup/Data/Status TRBs on the EP0 transfer ring.
        Err(8)
    }

    fn bulk_in(&mut self, _ep: Endpoint, _buf: &mut [u8]) -> Result<Completion, u64> {
        // TODO(xhci): Normal TRB(s) on the bulk IN ring; complete from Event Ring.
        Err(8)
    }

    fn bulk_out(&mut self, _ep: Endpoint, _buf: &[u8]) -> Result<Completion, u64> {
        // TODO(xhci): Normal TRB(s) on the bulk OUT ring; doorbell the slot/EP.
        Err(8)
    }
}
