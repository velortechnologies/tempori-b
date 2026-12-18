//! Controller IRQ wait for `usbd`, over the `Usb0` lease.

use tempori::driver::UsbHost;
use tempori::process::now;
use tempori_usb::irq::{Irq, WaitError};

/// Lease handle plus the count of IRQ deliveries the driver consumed.
pub struct UsbIrq {
    pub host: UsbHost,
    wakes: u32,
}

impl UsbIrq {
    /// Wraps the bound lease.
    pub fn new(host: UsbHost) -> Self {
        Self { host, wakes: 0 }
    }

    /// Consumes an IRQ that landed while the driver polled the event ring, without blocking.
    ///
    /// A completion that is already in the ring needs no wait, but its IRQ still arrives. `service`
    /// clears the device source before the line is re-armed.
    pub fn reap(&mut self, service: impl FnOnce()) {
        if let Ok(seq) = self.host.wait(now()) {
            self.wakes += 1;
            service();
            let _ = self.host.ack(seq);
        }
    }

    /// IRQ deliveries consumed so far.
    pub fn wakes(&self) -> u32 {
        self.wakes
    }
}

impl Irq for UsbIrq {
    fn wait(&mut self, deadline_ns: u64) -> Result<u64, WaitError> {
        match self.host.wait(deadline_ns) {
            Ok(seq) => {
                self.wakes += 1;
                Ok(seq)
            }
            Err(6) => Err(WaitError::Watchdog),
            Err(e) => Err(WaitError::Host(e)),
        }
    }

    fn ack(&mut self, event: u64) -> Result<(), WaitError> {
        self.host.ack(event).map_err(WaitError::Host)
    }

    fn now_ns(&self) -> u64 {
        now()
    }
}
