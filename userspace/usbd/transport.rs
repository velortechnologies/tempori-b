//! [`BulkTransport`] adapters for the `usbd` backends, and the sector 0 probe.

use crate::dwc2::Dwc2;
use crate::log::write_dec;
use crate::xhci::Xhci;
use tempori::dynamic::sleep_until;
use tempori::process::now;
use tempori::write;
use tempori_usb::bot::{SECTOR_SIZE, sector0_matches};
use tempori_usb::msc::{BulkTransport, DataDir, Disk, Error, XferError};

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

/// Probes the disk, reads LBA 0 and checks the smoke marker.
///
/// Prints `usbd: bot sector0 OK` only after the marker matches.
pub fn read_sector0<T: BulkTransport>(transport: T) -> Result<(), u64> {
    let mut disk = Disk::probe(transport).map_err(log_msc_error)?;
    write(b"usbd: msc ready blocks=");
    write_dec(disk.blocks() as u32);
    write(b" block=");
    write_dec(disk.block_len());
    write(b"\n");
    let mut sector = [0u8; SECTOR_SIZE];
    disk.read(0, &mut sector).map_err(log_msc_error)?;
    if !sector0_matches(&sector) {
        write(b"usbd: sector0 mismatch\n");
        return Err(6);
    }
    write(b"usbd: bot sector0 OK\n");
    crate::publish_vfs_stub();
    Ok(())
}

/// Logs the error variant and maps it to the `u64` exit codes of `usbd`.
fn log_msc_error(e: Error) -> u64 {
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
    };
    write(name);
    write(b"\n");
    match e {
        Error::Transport(XferError::Timeout) => 6,
        _ => 5,
    }
}
