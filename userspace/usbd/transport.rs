//! [`BulkTransport`] adapters for the `usbd` backends.

use crate::dwc2::Dwc2;
use crate::service::IrqReport;
use crate::xhci::Xhci;
use tempori::dynamic::sleep_until;
use tempori::process::now;
use tempori::write;
use tempori_usb::msc::{BulkTransport, DataDir, Error, XferError};

/// Bulk pipes of the xHCI Bulk-Only interface.
pub struct XhciBulk<'a> {
    hc: &'a mut Xhci,
}

impl<'a> XhciBulk<'a> {
    /// Wraps a configured xHCI backend.
    pub fn new(hc: &'a mut Xhci) -> Self {
        Self { hc }
    }
}

impl BulkTransport for XhciBulk<'_> {
    fn max_transfer(&self) -> usize {
        Xhci::MAX_BULK
    }

    fn bulk_out(&mut self, data: &[u8]) -> Result<usize, XferError> {
        self.hc.bulk_out_raw(data)
    }

    fn bulk_in(&mut self, buf: &mut [u8]) -> Result<usize, XferError> {
        self.hc.bulk_in_raw(buf)
    }

    fn clear_halt(&mut self, dir: DataDir) -> Result<(), XferError> {
        self.hc.clear_halt_ep(dir)
    }

    fn reset_recovery(&mut self) -> Result<(), XferError> {
        self.hc.class_reset()
    }

    fn delay_ms(&mut self, ms: u32) {
        delay_ms(ms);
    }
}

/// Bulk pipes of the DWC2 Bulk-Only interface.
pub struct Dwc2Bulk<'a> {
    hc: &'a mut Dwc2,
}

impl<'a> Dwc2Bulk<'a> {
    /// Wraps a configured DWC2 backend.
    pub fn new(hc: &'a mut Dwc2) -> Self {
        Self { hc }
    }
}

impl BulkTransport for Dwc2Bulk<'_> {
    fn max_transfer(&self) -> usize {
        Dwc2::MAX_BULK
    }

    fn bulk_out(&mut self, data: &[u8]) -> Result<usize, XferError> {
        self.hc.bulk_out_raw(data)
    }

    fn bulk_in(&mut self, buf: &mut [u8]) -> Result<usize, XferError> {
        self.hc.bulk_in_raw(buf)
    }

    fn clear_halt(&mut self, dir: DataDir) -> Result<(), XferError> {
        self.hc.clear_halt_ep(dir)
    }

    fn reset_recovery(&mut self) -> Result<(), XferError> {
        self.hc.class_reset()
    }

    fn delay_ms(&mut self, ms: u32) {
        delay_ms(ms);
    }
}

fn delay_ms(ms: u32) {
    // BOT/SCSI readiness back-off, not completion polling.
    write(b"usbd: msc sense retry\n");
    sleep_until(now() + u64::from(ms) * 1_000_000);
}

/// Logs the error variant and maps it to the `u64` exit codes of `usbd`.
pub fn log_msc_error(e: Error) -> u64 {
    write(b"usbd: msc error ");
    let name: &[u8] = match e {
        Error::Transport(XferError::Stall) => b"transport-stall",
        Error::Transport(XferError::Timeout) => b"transport-timeout",
        Error::Transport(XferError::Device) => b"transport-device",
        Error::InvalidCsw => b"invalid-csw",
        Error::PhaseError => b"phase-error",
        Error::Check(_) => b"check-condition",
        Error::NotReady => b"not-ready",
        Error::BadLength => b"bad-length",
        Error::OutOfRange => b"out-of-range",
        Error::Protected => b"protected",
        Error::ShortTransfer => b"short-transfer",
    };
    write(name);
    write(b"\n");
    match e {
        Error::Transport(XferError::Timeout) => 6,
        _ => 5,
    }
}

impl IrqReport for XhciBulk<'_> {
    fn report_irq(&mut self) {
        self.hc.report_irq();
    }
}

impl IrqReport for Dwc2Bulk<'_> {
    fn report_irq(&mut self) {
        self.hc.report_irq();
    }
}
