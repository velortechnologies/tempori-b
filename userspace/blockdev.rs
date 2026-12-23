//! Client of a block endpoint such as `/bird/dev/sda`.
//!
//! One request is in flight at a time. The blocking calls [`BlockDevice::read`],
//! [`BlockDevice::write`] and [`BlockDevice::flush`] cover the usual case. A task that also waits
//! for other events starts a request with a `start_*` call, registers [`BlockDevice::fd`] in
//! [`super::bpoll`] for `READABLE` and then calls [`BlockDevice::finish`].
use super::{
    block::{BLOCK_LEN, MAX_BLOCKS, PAGE_LEN, Reply, Request, Status},
    bpoll::Fd,
    devfs::OPEN,
    dynamic::{recv, send_until},
    process::Pid,
    shm::{Access, Handle},
};

/// The registry is the parent process.
const REGISTRY: Pid = 0;
/// Kernel code of an expired deadline.
const TIMED_OUT: u64 = 6;
/// Kernel codes of a dead peer: before the wait and during it.
const NO_PEER: u64 = 3;
const PEER_CLOSED: u64 = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The registry has no such device or refused the client.
    Denied,
    /// The previous request has no reply yet, or no request is in flight.
    Busy,
    /// The deadline passed. The request stays in flight.
    TimedOut,
    /// The server process ended.
    Gone,
    /// The buffer is empty or not a multiple of [`BLOCK_LEN`], or it exceeds the request.
    BadLength,
    /// The server refused or failed the request.
    Device(Status),
    /// The server sent a malformed reply.
    Protocol,
    /// Any other kernel error.
    Kernel(u64),
}

impl From<u64> for Error {
    fn from(code: u64) -> Self {
        match code {
            TIMED_OUT => Self::TimedOut,
            NO_PEER | PEER_CLOSED => Self::Gone,
            code => Self::Kernel(code),
        }
    }
}

/// An open block endpoint. The session lasts until [`BlockDevice::close`] or the process exit.
///
/// A process has one session per server. A second open replaces the page of the first one.
///
/// The session belongs to the disk that was present at the open. After an unplug each request
/// ends with [`Error::Device`]`(`[`Status::Gone`]`)`, also when a new disk is present. Close the
/// device and open it again to reach the new disk.
pub struct BlockDevice {
    server: Pid,
    region: Handle,
    page: *mut u8,
    fd: Fd,
    in_flight: Option<Request>,
    blocks: u64,
}

impl BlockDevice {
    /// Opens the device `id` through the registry and reads its capacity.
    ///
    /// Only the calling thread can use the device: the kernel ties the channel to it.
    pub fn open(id: u64, deadline: u64) -> Result<Self, Error> {
        send_until(REGISTRY, OPEN | id, deadline)?;
        let server = recv(REGISTRY, deadline)?;
        if server == u64::MAX {
            return Err(Error::Denied);
        }
        let region = Handle::from_token(recv(server, deadline)?)?;
        let fd = Fd::ipc(server).inspect_err(|_| {
            let _ = region.close();
        })?;
        let mut dev = Self {
            server,
            region,
            page: core::ptr::null_mut(),
            fd,
            in_flight: None,
            blocks: 0,
        };
        match dev.connect(deadline) {
            Ok(()) => Ok(dev),
            Err(e) => {
                let _ = dev.close(deadline);
                Err(e)
            }
        }
    }

    /// Maps the page of the session and reads the capacity.
    fn connect(&mut self, deadline: u64) -> Result<(), Error> {
        self.page = self.region.map(Access::ReadWrite)?;
        self.start(Request::Capacity, deadline)?;
        let mut raw = [0u8; 8];
        self.finish(&mut raw, deadline)?;
        self.blocks = u64::from_le_bytes(raw);
        Ok(())
    }

    /// Address of the shared page. The page belongs to the server and ends with it.
    fn page(&self) -> Result<*mut u8, Error> {
        self.region.pages().map_err(|_| Error::Gone)?;
        Ok(self.page)
    }

    /// Ends the use of the device and frees its mapping and descriptor.
    ///
    /// Waits for the reply of a request in flight, so that the next open does not receive it.
    pub fn close(mut self, deadline: u64) -> Result<(), Error> {
        let reply = match self.in_flight.take() {
            Some(_) => recv(self.server, deadline).map(|_| ()),
            None => Ok(()),
        };
        let _ = self.fd.close();
        let _ = self.region.close();
        reply.map_err(Error::from)
    }

    /// Number of blocks of [`BLOCK_LEN`] bytes.
    pub fn blocks(&self) -> u64 {
        self.blocks
    }

    /// Descriptor for bpoll. `READABLE` means that [`Self::finish`] does not wait. `HANGUP` means
    /// that the server ended.
    pub fn fd(&self) -> Fd {
        self.fd
    }

    /// Starts a read of 1 to [`MAX_BLOCKS`] blocks.
    pub fn start_read(&mut self, lba: u32, blocks: u8, deadline: u64) -> Result<(), Error> {
        if !(1..=MAX_BLOCKS).contains(&blocks) {
            return Err(Error::BadLength);
        }
        self.start(Request::Read { lba, blocks }, deadline)
    }

    /// Starts a write of 1 to [`MAX_BLOCKS`] blocks.
    pub fn start_write(&mut self, lba: u32, data: &[u8], deadline: u64) -> Result<(), Error> {
        if data.is_empty() || data.len() > PAGE_LEN || data.len() % BLOCK_LEN != 0 {
            return Err(Error::BadLength);
        }
        if self.in_flight.is_some() {
            return Err(Error::Busy);
        }
        let page = self.page()?;
        // SAFETY: the page is mapped for PAGE_LEN bytes. The server does not touch it without a
        // request in flight.
        unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), page, data.len()) };
        let blocks = (data.len() / BLOCK_LEN) as u8;
        self.start(Request::Write { lba, blocks }, deadline)
    }

    /// Starts a flush of the device write cache.
    pub fn start_flush(&mut self, deadline: u64) -> Result<(), Error> {
        self.start(Request::Flush, deadline)
    }

    fn start(&mut self, req: Request, deadline: u64) -> Result<(), Error> {
        if self.in_flight.is_some() {
            return Err(Error::Busy);
        }
        send_until(self.server, u64::from(req), deadline)?;
        self.in_flight = Some(req);
        Ok(())
    }

    /// Takes the reply of the started request. A read copies its data to the start of `out`.
    ///
    /// Returns the byte count that the server moved. After [`Error::TimedOut`] the request is
    /// still in flight: call `finish` again.
    pub fn finish(&mut self, out: &mut [u8], deadline: u64) -> Result<usize, Error> {
        let req = self.in_flight.ok_or(Error::Busy)?;
        let expected = match req {
            Request::Read { blocks, .. } | Request::Write { blocks, .. } => {
                usize::from(blocks) * BLOCK_LEN
            }
            Request::Capacity => size_of::<u64>(),
            Request::Flush => 0,
        };
        let fills_out = matches!(req, Request::Read { .. } | Request::Capacity);
        if fills_out && out.len() < expected {
            return Err(Error::BadLength);
        }
        let word = recv(self.server, deadline)?;
        self.in_flight = None;
        let reply = Reply::try_from(word).map_err(|_| Error::Protocol)?;
        if reply.status != Status::Ok {
            return Err(Error::Device(reply.status));
        }
        if reply.len as usize != expected {
            return Err(Error::Protocol);
        }
        if fills_out {
            let page = self.page()?;
            // SAFETY: `expected` is at most PAGE_LEN and `out` holds it. The server wrote the
            // page before the reply and leaves it alone until the next request.
            unsafe { core::ptr::copy_nonoverlapping(page, out.as_mut_ptr(), expected) };
        }
        Ok(expected)
    }

    /// Reads `buf.len() / BLOCK_LEN` blocks from `lba`.
    pub fn read(&mut self, lba: u32, buf: &mut [u8], deadline: u64) -> Result<(), Error> {
        self.check(lba, buf.len())?;
        for (i, chunk) in buf.chunks_mut(PAGE_LEN).enumerate() {
            let at = lba + i as u32 * u32::from(MAX_BLOCKS);
            self.start_read(at, (chunk.len() / BLOCK_LEN) as u8, deadline)?;
            self.finish(chunk, deadline)?;
        }
        Ok(())
    }

    /// Writes `data.len() / BLOCK_LEN` blocks from `lba`. An error can leave earlier blocks
    /// written. Call [`Self::flush`] to move the data to the medium.
    pub fn write(&mut self, lba: u32, data: &[u8], deadline: u64) -> Result<(), Error> {
        self.check(lba, data.len())?;
        for (i, chunk) in data.chunks(PAGE_LEN).enumerate() {
            let at = lba + i as u32 * u32::from(MAX_BLOCKS);
            self.start_write(at, chunk, deadline)?;
            self.finish(&mut [], deadline)?;
        }
        Ok(())
    }

    /// Moves the write cache of the device to the medium.
    pub fn flush(&mut self, deadline: u64) -> Result<(), Error> {
        self.start_flush(deadline)?;
        self.finish(&mut [], deadline).map(|_| ())
    }

    fn check(&self, lba: u32, len: usize) -> Result<(), Error> {
        if len == 0 || len % BLOCK_LEN != 0 {
            return Err(Error::BadLength);
        }
        if u64::from(lba) + (len / BLOCK_LEN) as u64 > self.blocks {
            return Err(Error::Device(Status::Range));
        }
        Ok(())
    }
}
