//! What the block service needs from a host controller backend.

use tempori::dynamic::sleep_until;
use tempori::process::now;
use tempori::write;
use tempori_usb::msc::BulkTransport;

/// Error code of a transfer that ended because the device lost its connection.
pub const ERR_GONE: u64 = 4;

/// Where the configured Bulk-Only interface sits.
#[derive(Clone, Copy)]
pub struct Storage {
    /// 1 = xHCI, 2 = DWC2.
    pub backend: u8,
    /// Slot Context speed code, 0 when the backend does not report one.
    pub speed: u8,
    /// Root port number.
    pub port: u8,
    /// Hub port number, 0 when the device sits on the root port.
    pub hub_port: u8,
}

impl Storage {
    /// Registration word: `backend | speed << 8 | port << 16 | hub_port << 24`.
    pub fn word(self) -> u64 {
        u64::from(self.backend)
            | u64::from(self.speed) << 8
            | u64::from(self.port) << 16
            | u64::from(self.hub_port) << 24
    }
}

/// Host controller that brings one storage device up and down.
///
/// The bulk transfers of [`BulkTransport`] reach the attached device.
pub trait StorageHost: BulkTransport {
    /// Consumes a pending controller IRQ and records port changes. Does not wait for a new IRQ.
    fn service(&mut self);

    /// Enumerates waiting connections until one is a storage device. Returns `None` when no
    /// connection waits. Call it without an attached device only.
    fn attach(&mut self) -> Option<Storage>;

    /// Indicates whether the storage device is still connected.
    fn attached(&self) -> bool;

    /// Releases the controller resources of the storage device.
    fn detach(&mut self);

    /// Controller IRQ deliveries so far.
    fn irq_wakes(&self) -> u32;
}

/// Waits before the next SCSI readiness check. This is a back-off, not completion polling.
pub fn retry_delay_ms(ms: u32) {
    write(b"usbd: msc sense retry\n");
    sleep_until(now() + u64::from(ms) * 1_000_000);
}
