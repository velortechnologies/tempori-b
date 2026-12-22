//! Block endpoint of `usbd`: register `sda` with the supervisor, then serve clients.
//!
//! A client gets the server pid through the registry (`OPEN` handshake). It sends one shared
//! page, then block requests. The server moves data between the page and its own buffer. The
//! page is not DMA memory, so the page grants no controller access.

use crate::log::write_dec;
use crate::transport::log_msc_error;
use tempori::block::{BLOCK_LEN, PAGE_LEN, Reply, Request, Status};
use tempori::devfs::{NO_DEVICE, REGISTER, SDA_ID};
use tempori::dynamic::{recv, send, send_until};
use tempori::process::Pid;
use tempori::process::now;
use tempori::shm::{Access, Handle};
use tempori::write;
use tempori_usb::msc::{BulkTransport, Disk, Error};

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
    if disk.block_len() as usize != BLOCK_LEN {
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
    match Request::try_from(word) {
        Ok(req) => match execute(disk, req, page) {
            Ok(len) => Reply {
                status: Status::Ok,
                len: len as u32,
            },
            Err(e) => failure(e),
        },
        Err(_) => Reply {
            status: Status::BadRequest,
            len: 0,
        },
    }
}

/// Runs one request and returns the byte count that it moved.
fn execute<T: BulkTransport>(
    disk: &mut Disk<T>,
    req: Request,
    page: *mut u8,
) -> Result<usize, Error> {
    let mut buf = [0u8; PAGE_LEN];
    match req {
        Request::Read { lba, blocks } => {
            let data = &mut buf[..usize::from(blocks) * BLOCK_LEN];
            disk.read(lba, data)?;
            // SAFETY: the page is mapped for PAGE_LEN bytes, and `data` is not longer.
            unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), page, data.len()) };
            Ok(data.len())
        }
        Request::Write { lba, blocks } => {
            let data = &mut buf[..usize::from(blocks) * BLOCK_LEN];
            // SAFETY: as above. The private copy keeps the data stable if the client writes
            // into the page during the transfer.
            unsafe { core::ptr::copy_nonoverlapping(page, data.as_mut_ptr(), data.len()) };
            disk.write(lba, data)?;
            Ok(data.len())
        }
        Request::Flush => disk.flush().map(|()| 0),
        Request::Capacity => {
            let raw = disk.blocks().to_le_bytes();
            // SAFETY: the page is mapped for PAGE_LEN bytes.
            unsafe { core::ptr::copy_nonoverlapping(raw.as_ptr(), page, raw.len()) };
            Ok(raw.len())
        }
    }
}

fn failure(e: Error) -> Reply {
    let status = match e {
        Error::OutOfRange => Status::Range,
        Error::Protected => Status::Protected,
        e => {
            log_msc_error(e);
            Status::Io
        }
    };
    Reply { status, len: 0 }
}
