//! Block endpoint of `usbd`: register `sda` with the supervisor, then serve clients.
//!
//! A client gets the server pid through the registry (`OPEN` handshake). It sends one shared
//! page, then block requests. The server reads through the Bulk-Only pipes into its own buffer
//! and copies into the page. The page is not DMA memory, so the page grants no controller access.

use crate::log::write_dec;
use crate::transport::log_msc_error;
use tempori::devfs::{NO_DEVICE, REGISTER, SDA_ID};
use tempori::dynamic::{recv, send, send_until};
use tempori::process::Pid;
use tempori::process::now;
use tempori::shm::{Access, Handle};
use tempori::write;
use tempori_usb::block::{Reply, Request, Status};
use tempori_usb::bot::SECTOR_SIZE;
use tempori_usb::msc::{BulkTransport, Disk};

/// The supervisor is the parent process.
const REGISTRY: Pid = 0;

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
    fn word(self) -> u64 {
        u64::from(self.backend)
            | u64::from(self.speed) << 8
            | u64::from(self.port) << 16
            | u64::from(self.hub_port) << 24
    }
}

/// Transports that can report their IRQ delivery count.
pub trait IrqReport {
    fn report_irq(&mut self);
}

/// Tells the registry that the bus has no storage interface.
pub fn no_device() {
    write(b"usbd: no storage interface\n");
    let _ = send(REGISTRY, NO_DEVICE);
}

/// Probes the disk, registers `sda` and serves clients until the registry goes away.
pub fn serve<T: BulkTransport + IrqReport>(transport: T, storage: Storage) -> Result<(), u64> {
    let mut disk = match Disk::probe(transport) {
        Ok(disk) => disk,
        Err(e) => {
            let code = log_msc_error(e);
            let _ = send(REGISTRY, NO_DEVICE);
            return Err(code);
        }
    };
    if disk.block_len() as usize != SECTOR_SIZE {
        write(b"usbd: unsupported block length\n");
        let _ = send(REGISTRY, NO_DEVICE);
        return Err(5);
    }
    write(b"usbd: msc ready blocks=");
    write_dec(disk.blocks() as u32);
    write(b" block=");
    write_dec(disk.block_len());
    write(b"\n");
    disk.transport_mut().report_irq();

    let info = [disk.blocks(), u64::from(disk.block_len()), storage.word()];
    // Each word waits until the registry takes the previous one.
    let end = now() + 5_000_000_000;
    send_until(REGISTRY, REGISTER | SDA_ID, end)?;
    for word in info {
        send_until(REGISTRY, word, end)?;
    }
    write(b"usbd: registered sda\n");
    write(b"usbd: ready\n");

    while let Ok(client) = recv(REGISTRY, u64::MAX) {
        if client == 0 || client == u64::MAX {
            break;
        }
        session(&mut disk, client);
    }
    Ok(())
}

fn session<T: BulkTransport>(disk: &mut Disk<T>, client: Pid) {
    let Ok(token) = recv(client, u64::MAX) else {
        return;
    };
    let Ok(region) = Handle::from_token(token) else {
        return;
    };
    if region.pages() != Ok(1) {
        return;
    }
    let Ok(page) = region.map(Access::ReadWrite) else {
        return;
    };
    while let Ok(word) = recv(client, u64::MAX) {
        let reply = answer(disk, word, page);
        if send_until(client, u64::from(reply), now() + 5_000_000_000).is_err() {
            break;
        }
    }
    let _ = region.unmap();
}

fn answer<T: BulkTransport>(disk: &mut Disk<T>, word: u64, page: *mut u8) -> Reply {
    let fail = |status| Reply { status, len: 0 };
    let Ok(Request::Read { lba, blocks }) = Request::try_from(word) else {
        return fail(Status::BadRequest);
    };
    if u64::from(lba) + u64::from(blocks) > disk.blocks() {
        return fail(Status::Range);
    }
    let mut sector = [0u8; SECTOR_SIZE];
    for i in 0..u32::from(blocks) {
        if disk.read(lba + i, &mut sector).is_err() {
            write(b"usbd: block read failed\n");
            return fail(Status::Io);
        }
        // SAFETY: the page holds MAX_BLOCKS sectors and `blocks <= MAX_BLOCKS`.
        unsafe {
            core::ptr::copy_nonoverlapping(
                sector.as_ptr(),
                page.add(i as usize * SECTOR_SIZE),
                SECTOR_SIZE,
            );
        }
    }
    Reply {
        status: Status::Ok,
        len: u32::from(blocks) * SECTOR_SIZE as u32,
    }
}
