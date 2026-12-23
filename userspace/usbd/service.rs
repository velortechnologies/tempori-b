//! Block endpoint of `usbd`: registers `sda` while a disk is present and serves its clients.
//!
//! One bpoll loop waits for the controller IRQ, the registry and every client. A client gets the
//! server pid through the registry (`OPEN` handshake). The server creates one shared page for the
//! session and sends it to the client. The client then sends block requests. The page belongs to
//! the server, so it stays valid when a client exits in the middle of a request. The page is not
//! DMA memory, so it grants no controller access.
//!
//! Each disk that registers gets a new generation. A session belongs to the generation that was
//! present at its open. Its requests get `Gone` after that disk is unplugged.

use crate::host::{Storage, StorageHost};
use crate::log::log_msc_error;
use tempori::block::{BLOCK_LEN, PAGE_LEN, Reply, Request, Status};
use tempori::bpoll::{Bpoll, Event, Fd, HANGUP, READABLE, Token};
use tempori::devfs::{NO_DEVICE, REGISTER, REMOVED, SDA_ID};
use tempori::dynamic::{Interrupt, recv, send, send_until};
use tempori::line::Line;
use tempori::process::Pid;
use tempori::process::now;
use tempori::shm::{self, Access, Handle};
use tempori::write;
use tempori_usb::msc::{BulkTransport, Disk, Error};
use tempori_usb::session::Sessions;

/// The supervisor is the parent process.
const REGISTRY: Pid = 0;
/// Clients with an open session.
const MAX_SESSIONS: usize = 4;
const IRQ_TOKEN: Token = Token(MAX_SESSIONS as u32);
const REGISTRY_TOKEN: Token = Token(MAX_SESSIONS as u32 + 1);
/// Generation of a session that was opened without a disk. No disk has it.
const NO_DISK: u32 = 0;

const fn refusal(status: Status) -> Reply {
    Reply { status, len: 0 }
}

/// Channel and shared page of one client. The process owns the page.
#[derive(Clone, Copy)]
struct Link {
    fd: Fd,
    region: Handle,
    page: *mut u8,
}

impl Link {
    fn new(client: Pid) -> Result<Self, u64> {
        let fd = Fd::ipc(client)?;
        let region = shm::create(1).inspect_err(|_| {
            let _ = fd.close();
        })?;
        let mut link = Self {
            fd,
            region,
            page: core::ptr::null_mut(),
        };
        let mapped = region.map(Access::ReadWrite).and_then(|page| {
            link.page = page;
            region.send_to(client, Access::ReadWrite)
        });
        match mapped {
            Ok(()) => Ok(link),
            Err(e) => {
                link.close();
                Err(e)
            }
        }
    }

    fn close(self) {
        let _ = self.fd.close();
        let _ = self.region.close();
    }
}

/// Wait set and sessions of the service.
struct Front {
    poll: Bpoll,
    sessions: Sessions<Link, MAX_SESSIONS>,
}

impl Front {
    fn new() -> Result<Self, u64> {
        let poll = Bpoll::new()?;
        poll.register(Fd::interrupt(Interrupt::Usb)?, IRQ_TOKEN, READABLE)?;
        poll.register(Fd::ipc(REGISTRY)?, REGISTRY_TOKEN, READABLE)?;
        Ok(Self {
            poll,
            sessions: Sessions::new(),
        })
    }

    /// Waits for work and returns the ready events.
    fn wait(&self) -> Result<Ready, u64> {
        let mut events = [Event::default(); MAX_SESSIONS + 2];
        let len = self.poll.wait(&mut events, u64::MAX)?;
        Ok(Ready { events, len })
    }

    /// Opens a session for each client that the registry announces.
    ///
    /// Run it between [`Self::wait()`] and [`Self::answer()`]. The client needs the page of its
    /// session before the first request, so a ready client already has its new session.
    fn admit(&mut self, generation: u32) {
        while let Ok(client) = recv(REGISTRY, now()) {
            if self.open(client, generation).is_err() {
                write(b"usbd: client refused\n");
            }
        }
    }

    fn open(&mut self, client: Pid, generation: u32) -> Result<(), u64> {
        let link = Link::new(client)?;
        let slot = match self.sessions.open(client, generation, link) {
            Ok((slot, old)) => {
                if let Some(old) = old {
                    let _ = self.poll.unregister(old.fd);
                    old.close();
                }
                slot
            }
            Err(link) => {
                link.close();
                return Err(2);
            }
        };
        self.poll
            .register(link.fd, Token(slot as u32), READABLE)
            .inspect_err(|_| self.close(slot))
    }

    fn close(&mut self, slot: usize) {
        if let Some(link) = self.sessions.close(slot) {
            let _ = self.poll.unregister(link.fd);
            link.close();
        }
    }

    /// Takes one word of each ready client. `reply` gets the generation of the session, the
    /// request word and the shared page.
    fn answer(&mut self, ready: &Ready, mut reply: impl FnMut(u32, u64, *mut u8) -> Reply) {
        for event in ready.clients() {
            let slot = event.token.0 as usize;
            let Some(session) = self.sessions.get_mut(slot) else {
                continue;
            };
            let client = session.client;
            // A session that opened after the wait may have no word yet.
            let word = match recv(client, now()) {
                Ok(word) => word,
                Err(_) => {
                    if event.flags & HANGUP != 0 {
                        self.close(slot);
                    }
                    continue;
                }
            };
            let reply = reply(session.generation, word, session.state.page);
            // The client waits for the reply, so its slot is free.
            if send(client, u64::from(reply)).is_err() {
                self.close(slot);
            }
        }
    }
}

/// Events of one wait.
struct Ready {
    events: [Event; MAX_SESSIONS + 2],
    len: usize,
}

impl Ready {
    fn clients(&self) -> impl Iterator<Item = &Event> {
        self.events[..self.len]
            .iter()
            .filter(|e| (e.token.0 as usize) < MAX_SESSIONS)
    }
}

/// Tells the registry that no storage is present.
pub fn no_device() {
    write(b"usbd: no storage interface\n");
    let _ = send(REGISTRY, NO_DEVICE);
}

/// Serves disks as they come and go, until the process is stopped.
pub fn run<H: StorageHost>(host: &mut H) -> Result<(), u64> {
    let mut front = Front::new()?;
    let mut generation = NO_DISK;
    let mut reported = false;
    loop {
        if let Some(storage) = host.attach() {
            // A device that fails the probe stays unused until it is plugged again.
            let Some(mut disk) = probe(&mut *host) else {
                host.detach();
                continue;
            };
            generation += 1;
            reported = true;
            register(&mut disk, storage)?;
            while disk.transport_mut().attached() {
                let ready = front.wait()?;
                disk.transport_mut().service();
                front.admit(generation);
                front.answer(&ready, |opened, word, page| {
                    if opened == generation {
                        answer(&mut disk, word, page)
                    } else {
                        refusal(Status::Gone)
                    }
                });
            }
            host.detach();
            write(b"usbd: sda removed\n");
            send_until(REGISTRY, REMOVED | SDA_ID, registry_deadline())?;
            continue;
        }
        if !reported {
            reported = true;
            no_device();
        }
        let ready = front.wait()?;
        host.service();
        front.admit(NO_DISK);
        front.answer(&ready, |_, _, _| refusal(Status::Gone));
    }
}

fn probe<H: StorageHost>(host: &mut H) -> Option<Disk<&mut H>> {
    let mut disk = Disk::probe(host).map_err(log_msc_error).ok()?;
    if disk.block_len() as usize != BLOCK_LEN {
        write(b"usbd: unsupported block length\n");
        return None;
    }
    let mut ready = Line::new(b"usbd: msc ready blocks=")
        .dec(disk.blocks())
        .text(b" block=")
        .dec(disk.block_len().into());
    write(ready.bytes());
    disk.transport_mut().service();
    let wakes = disk.transport_mut().irq_wakes();
    write(Line::new(b"usbd: irq wakes=").dec(wakes.into()).bytes());
    Some(disk)
}

fn registry_deadline() -> u64 {
    now() + 5_000_000_000
}

/// Registers `sda`. Each word waits until the registry takes the previous one.
fn register<H: StorageHost>(disk: &mut Disk<&mut H>, storage: Storage) -> Result<(), u64> {
    let end = registry_deadline();
    for word in [
        REGISTER | SDA_ID,
        disk.blocks(),
        u64::from(disk.block_len()),
        storage.word(),
    ] {
        send_until(REGISTRY, word, end)?;
    }
    write(b"usbd: registered sda\n");
    write(b"usbd: ready\n");
    Ok(())
}

fn answer<H: StorageHost>(disk: &mut Disk<&mut H>, word: u64, page: *mut u8) -> Reply {
    let Ok(req) = Request::try_from(word) else {
        return refusal(Status::BadRequest);
    };
    match execute(disk, req, page) {
        Ok(len) => Reply {
            status: Status::Ok,
            len: len as u32,
        },
        Err(Error::OutOfRange) => refusal(Status::Range),
        Err(Error::Protected) => refusal(Status::Protected),
        Err(_) if !disk.transport_mut().attached() => refusal(Status::Gone),
        Err(e) => {
            log_msc_error(e);
            refusal(Status::Io)
        }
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
