//! Bulk-Only Transport command engine and a SCSI disk probe over a [`BulkTransport`].
//!
//! The command rule follows USB Mass Storage Bulk-Only Transport 1.0 §5 and §6.7.
//! `Disk::probe()` runs INQUIRY, a sense-driven TEST UNIT READY loop and READ CAPACITY(10).

use crate::bot::{Cbw, Csw};

/// Standard INQUIRY response length.
const INQUIRY_LEN: u8 = 36;
/// Fixed-format sense data length that REQUEST SENSE asks for.
const SENSE_LEN: u8 = 18;
/// Sense key meaning "no usable key", used when REQUEST SENSE itself fails.
const SENSE_KEY_UNKNOWN: u8 = 0xff;

/// SCSI sense keys (SPC-4 §4.5.6).
pub mod sense_key {
    /// Logical unit is not ready.
    pub const NOT_READY: u8 = 0x2;
    /// The command or a field of it is not supported.
    pub const ILLEGAL_REQUEST: u8 = 0x5;
    /// Logical unit reset or media changed.
    pub const UNIT_ATTENTION: u8 = 0x6;
    /// The medium is write protected.
    pub const DATA_PROTECT: u8 = 0x7;
}

/// Bulk transfer failure reported by a [`BulkTransport`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum XferError {
    /// Endpoint returned STALL.
    Stall,
    /// Transfer did not complete in time.
    Timeout,
    /// Any other controller or device error.
    Device,
}

/// Direction of a bulk endpoint or of a command data stage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DataDir {
    /// No data stage.
    None,
    /// Device to host.
    In,
    /// Host to device.
    Out,
}

/// Bulk pipes of one Bulk-Only interface, implemented per host controller.
pub trait BulkTransport {
    /// Largest byte count of one [`Self::bulk_out()`] or [`Self::bulk_in()`] call.
    fn max_transfer(&self) -> usize;

    /// Sends `data` on the bulk OUT endpoint and returns the byte count.
    fn bulk_out(&mut self, data: &[u8]) -> Result<usize, XferError>;

    /// Reads up to `buf.len()` bytes from the bulk IN endpoint and returns the byte count.
    fn bulk_in(&mut self, buf: &mut [u8]) -> Result<usize, XferError>;

    /// `CLEAR_FEATURE(ENDPOINT_HALT)` on the bulk endpoint for `dir` (+ xHCI Reset Endpoint).
    fn clear_halt(&mut self, dir: DataDir) -> Result<(), XferError>;

    /// Bulk-Only Mass Storage Reset (class request `0xFF`), then clear halt on both endpoints.
    fn reset_recovery(&mut self) -> Result<(), XferError>;

    /// Waits `ms` milliseconds. Used for the SCSI readiness back-off only.
    fn delay_ms(&mut self, ms: u32);
}

impl<T: BulkTransport> BulkTransport for &mut T {
    fn max_transfer(&self) -> usize {
        T::max_transfer(self)
    }

    fn bulk_out(&mut self, data: &[u8]) -> Result<usize, XferError> {
        T::bulk_out(self, data)
    }

    fn bulk_in(&mut self, buf: &mut [u8]) -> Result<usize, XferError> {
        T::bulk_in(self, buf)
    }

    fn clear_halt(&mut self, dir: DataDir) -> Result<(), XferError> {
        T::clear_halt(self, dir)
    }

    fn reset_recovery(&mut self) -> Result<(), XferError> {
        T::reset_recovery(self)
    }

    fn delay_ms(&mut self, ms: u32) {
        T::delay_ms(self, ms);
    }
}

/// Fixed-format sense data fields.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Sense {
    /// Sense key.
    pub key: u8,
    /// Additional sense code.
    pub asc: u8,
    /// Additional sense code qualifier.
    pub ascq: u8,
}

impl From<&[u8; SENSE_LEN as usize]> for Sense {
    fn from(raw: &[u8; SENSE_LEN as usize]) -> Self {
        Self {
            key: raw[2] & 0x0f,
            asc: raw[12],
            ascq: raw[13],
        }
    }
}

/// Possible errors returned by [`Disk`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// A bulk transfer failed.
    Transport(XferError),
    /// The CSW has a bad signature, tag or residue.
    InvalidCsw,
    /// The device reported a phase error.
    PhaseError,
    /// The command failed with this sense data.
    Check(Sense),
    /// The unit stayed not ready through every retry.
    NotReady,
    /// The buffer is empty or not a block multiple, or the block length does not fit the
    /// transport.
    BadLength,
    /// The range ends after the last block. No command was sent.
    OutOfRange,
    /// The medium is write protected.
    Protected,
    /// The command passed but moved fewer bytes than requested.
    ShortTransfer,
}

impl From<XferError> for Error {
    fn from(e: XferError) -> Self {
        Self::Transport(e)
    }
}

/// Outcome of one CBW, data stage, CSW sequence.
enum Status {
    Passed { actual: usize, residue: u32 },
    Failed,
}

/// Data stage of one command.
enum Data<'a> {
    None,
    In(&'a mut [u8]),
    Out(&'a [u8]),
}

/// SCSI disk behind a Bulk-Only interface.
pub struct Disk<T> {
    transport: T,
    tag: u32,
    block_len: u32,
    blocks: u64,
}

impl<T: BulkTransport> Disk<T> {
    /// Maximum TEST UNIT READY attempts while the unit reports UNIT ATTENTION or NOT READY.
    pub const READY_RETRIES: u32 = 20;
    /// Delay between readiness attempts.
    pub const READY_DELAY_MS: u32 = 50;

    /// Runs INQUIRY, waits until the unit is ready, then reads the capacity.
    pub fn probe(transport: T) -> Result<Self, Error> {
        let mut disk = Self {
            transport,
            tag: 0,
            block_len: 0,
            blocks: 0,
        };
        let mut inquiry = [0u8; INQUIRY_LEN as usize];
        let cbw = Cbw::inquiry(disk.next_tag(), INQUIRY_LEN);
        disk.command(cbw, Data::In(&mut inquiry))?;
        disk.wait_ready()?;
        let mut cap = [0u8; 8];
        let cbw = Cbw::read_capacity10(disk.next_tag());
        disk.command(cbw, Data::In(&mut cap))?;
        let last_lba = u32::from_be_bytes([cap[0], cap[1], cap[2], cap[3]]);
        disk.block_len = u32::from_be_bytes([cap[4], cap[5], cap[6], cap[7]]);
        if disk.block_len == 0 {
            return Err(Error::BadLength);
        }
        disk.blocks = u64::from(last_lba) + 1;
        Ok(disk)
    }

    /// Reads `buf.len() / block_len()` blocks from `lba`.
    ///
    /// Sends one READ(10) per transport-sized chunk. On an error `buf` holds unspecified data.
    pub fn read(&mut self, lba: u32, buf: &mut [u8]) -> Result<(), Error> {
        let chunk_len = self.chunk_len(lba, buf.len())?;
        let mut at = lba;
        for chunk in buf.chunks_mut(chunk_len) {
            let blocks = self.blocks_in(chunk.len());
            let cbw = Cbw::read10_blocks(self.next_tag(), at, blocks, self.block_len);
            self.transfer(cbw, Data::In(chunk))?;
            at += u32::from(blocks);
        }
        Ok(())
    }

    /// Writes `data.len() / block_len()` blocks from `lba`.
    ///
    /// Sends one WRITE(10) per transport-sized chunk and stops at the first error. Earlier
    /// chunks stay written. The device can hold the data in its write cache.
    pub fn write(&mut self, lba: u32, data: &[u8]) -> Result<(), Error> {
        let chunk_len = self.chunk_len(lba, data.len())?;
        let mut at = lba;
        for chunk in data.chunks(chunk_len) {
            let blocks = self.blocks_in(chunk.len());
            let cbw = Cbw::write10_blocks(self.next_tag(), at, blocks, self.block_len);
            self.transfer(cbw, Data::Out(chunk))?;
            at += u32::from(blocks);
        }
        Ok(())
    }

    /// Moves the write cache of the device to the medium.
    ///
    /// A device without SYNCHRONIZE CACHE(10) has no cache to flush, so that case passes.
    pub fn flush(&mut self) -> Result<(), Error> {
        let cbw = Cbw::synchronize_cache10(self.next_tag());
        match self.command(cbw, Data::None) {
            Ok(_) => Ok(()),
            Err(Error::Check(sense)) if sense.key == sense_key::ILLEGAL_REQUEST => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Block length in bytes.
    pub fn block_len(&self) -> u32 {
        self.block_len
    }

    /// Number of blocks.
    pub fn blocks(&self) -> u64 {
        self.blocks
    }

    /// Borrows the transport.
    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    /// Checks a request of `len` bytes at `lba` and returns the byte count of one command.
    fn chunk_len(&self, lba: u32, len: usize) -> Result<usize, Error> {
        let block_len = self.block_len as usize;
        let per_command = (self.transport.max_transfer() / block_len).min(usize::from(u16::MAX));
        if len == 0 || len % block_len != 0 || per_command == 0 {
            return Err(Error::BadLength);
        }
        if u64::from(lba) + (len / block_len) as u64 > self.blocks {
            return Err(Error::OutOfRange);
        }
        Ok(per_command * block_len)
    }

    /// Block count of a chunk. [`Self::chunk_len()`] keeps it within `u16`.
    fn blocks_in(&self, chunk_len: usize) -> u16 {
        (chunk_len / self.block_len as usize) as u16
    }

    /// Runs one READ(10) or WRITE(10) and requires every requested byte.
    fn transfer(&mut self, cbw: Cbw, data: Data) -> Result<(), Error> {
        let requested = cbw.d_cbw_data_transfer_length as usize;
        match self.command(cbw, data) {
            Ok((actual, 0)) if actual == requested => Ok(()),
            Ok(_) => Err(Error::ShortTransfer),
            Err(Error::Check(sense)) if sense.key == sense_key::DATA_PROTECT => {
                Err(Error::Protected)
            }
            Err(e) => Err(e),
        }
    }

    fn next_tag(&mut self) -> u32 {
        self.tag = self.tag.wrapping_add(1);
        self.tag
    }

    fn wait_ready(&mut self) -> Result<(), Error> {
        for _ in 0..Self::READY_RETRIES {
            let cbw = Cbw::test_unit_ready(self.next_tag());
            match self.command(cbw, Data::None) {
                Ok(_) => return Ok(()),
                Err(Error::Check(sense))
                    if matches!(sense.key, sense_key::UNIT_ATTENTION | sense_key::NOT_READY) =>
                {
                    self.transport.delay_ms(Self::READY_DELAY_MS);
                }
                Err(e) => return Err(e),
            }
        }
        Err(Error::NotReady)
    }

    /// Runs one command and returns the moved byte count and the CSW residue.
    /// A failed status triggers REQUEST SENSE and yields [`Error::Check`].
    fn command(&mut self, cbw: Cbw, data: Data) -> Result<(usize, u32), Error> {
        match self.exec(cbw, data)? {
            Status::Passed { actual, residue } => Ok((actual, residue)),
            Status::Failed => {
                let mut raw = [0u8; SENSE_LEN as usize];
                let cbw = Cbw::request_sense(self.next_tag(), SENSE_LEN);
                match self.exec(cbw, Data::In(&mut raw))? {
                    Status::Passed { .. } => Err(Error::Check(Sense::from(&raw))),
                    Status::Failed => Err(Error::Check(Sense {
                        key: SENSE_KEY_UNKNOWN,
                        asc: 0,
                        ascq: 0,
                    })),
                }
            }
        }
    }

    /// Runs one CBW, data stage, CSW sequence with the recovery rules of BOT §6.7.
    ///
    /// Every error ends in reset recovery. Without it the device could take the next CBW as
    /// data of the broken command.
    fn exec(&mut self, cbw: Cbw, data: Data) -> Result<Status, Error> {
        let result = self.exec_once(cbw, data);
        if result.is_err() {
            // The first error is the useful one. A failed reset shows up in the next command.
            let _ = self.transport.reset_recovery();
        }
        result
    }

    fn exec_once(&mut self, cbw: Cbw, data: Data) -> Result<Status, Error> {
        self.transport.bulk_out(&cbw.encode())?;

        let (moved, dir) = match data {
            Data::None => (Ok(0), DataDir::None),
            Data::In(buf) => (self.transport.bulk_in(buf), DataDir::In),
            Data::Out(buf) => (self.transport.bulk_out(buf), DataDir::Out),
        };
        let actual = match moved {
            Ok(n) => n,
            Err(XferError::Stall) => {
                self.transport.clear_halt(dir)?;
                0
            }
            Err(e) => return Err(e.into()),
        };

        let csw = self.read_csw()?;
        let residue = csw.d_csw_data_residue;
        if csw.d_csw_tag != cbw.d_cbw_tag || residue > cbw.d_cbw_data_transfer_length {
            return Err(Error::InvalidCsw);
        }
        match csw.b_csw_status {
            0 => Ok(Status::Passed { actual, residue }),
            1 => Ok(Status::Failed),
            2 => Err(Error::PhaseError),
            _ => Err(Error::InvalidCsw),
        }
    }

    /// Reads the CSW. A stall clears the halt and retries once.
    fn read_csw(&mut self) -> Result<Csw, Error> {
        let mut raw = [0u8; Csw::LEN];
        let n = match self.transport.bulk_in(&mut raw) {
            Err(XferError::Stall) => {
                self.transport.clear_halt(DataDir::In)?;
                self.transport.bulk_in(&mut raw)?
            }
            other => other?,
        };
        if n != Csw::LEN {
            return Err(Error::InvalidCsw);
        }
        Csw::decode(&raw).map_err(|_| Error::InvalidCsw)
    }
}

#[cfg(test)]
mod test {
    extern crate std;

    use std::vec::Vec;

    use super::{BulkTransport, DataDir, Disk, Error, XferError, sense_key};
    use crate::bot::{CBW_SIGNATURE, CSW_SIGNATURE, SECTOR0_MARK};

    const BLOCK: usize = 512;
    /// Blocks that hold data. READ CAPACITY reports the larger [`CAPACITY`].
    const BACKED: usize = 32;
    const CAPACITY: u32 = 0x4000;

    /// Data OUT stage that the LUN still expects.
    struct Incoming {
        at: usize,
        left: usize,
        discard: bool,
    }

    /// Simulates a BOT LUN: decodes each CBW, moves data, then answers the CSW.
    struct FakeLun {
        disk: Vec<u8>,
        max_transfer: usize,
        write_protected: bool,
        /// Media error for every command that touches this LBA.
        bad_lba: Option<u32>,
        /// Residue of the next READ(10) or WRITE(10) CSW.
        residue_once: u32,
        unit_attention: u32,
        not_ready: u32,
        phase_error_once: bool,
        stall_data_in_once: bool,
        stall_data_out_once: bool,
        time_out_data_out_once: bool,
        bad_tag_once: bool,
        sense: (u8, u8, u8),
        pending: Vec<u8>,
        incoming: Option<Incoming>,
        csw: Option<[u8; 13]>,
        /// `(opcode, lba, blocks)` of every READ(10) and WRITE(10).
        io: Vec<(u8, u32, u16)>,
        /// The LUN does not know SYNCHRONIZE CACHE(10).
        no_cache: bool,
        flushes: u32,
        resets: u32,
        clears: Vec<DataDir>,
        delays: u32,
    }

    impl FakeLun {
        fn new() -> Self {
            let mut disk = std::vec![0u8; BACKED * BLOCK];
            for (lba, block) in disk.chunks_mut(BLOCK).enumerate() {
                block.fill(lba as u8);
            }
            disk[..SECTOR0_MARK.len()].copy_from_slice(SECTOR0_MARK);
            Self {
                disk,
                max_transfer: 6 * BLOCK,
                write_protected: false,
                bad_lba: None,
                residue_once: 0,
                unit_attention: 0,
                not_ready: 0,
                phase_error_once: false,
                stall_data_in_once: false,
                stall_data_out_once: false,
                time_out_data_out_once: false,
                bad_tag_once: false,
                sense: (0, 0, 0),
                pending: Vec::new(),
                incoming: None,
                csw: None,
                io: Vec::new(),
                no_cache: false,
                flushes: 0,
                resets: 0,
                clears: Vec::new(),
                delays: 0,
            }
        }

        fn csw(tag: u32, residue: u32, status: u8) -> [u8; 13] {
            let mut c = [0u8; 13];
            c[0..4].copy_from_slice(&CSW_SIGNATURE.to_le_bytes());
            c[4..8].copy_from_slice(&tag.to_le_bytes());
            c[8..12].copy_from_slice(&residue.to_le_bytes());
            c[12] = status;
            c
        }

        /// Status of READ(10) or WRITE(10) before the data stage.
        fn io_status(&mut self, op: u8, lba: u32, blocks: u16) -> u8 {
            self.io.push((op, lba, blocks));
            if self.phase_error_once {
                self.phase_error_once = false;
                return 2;
            }
            if op == 0x2a && self.write_protected {
                self.sense = (0x07, 0x27, 0);
                return 1;
            }
            if self
                .bad_lba
                .is_some_and(|bad| (lba..lba + u32::from(blocks)).contains(&bad))
            {
                self.sense = (0x03, 0x11, 0);
                return 1;
            }
            0
        }
    }

    impl BulkTransport for FakeLun {
        fn max_transfer(&self) -> usize {
            self.max_transfer
        }

        fn bulk_out(&mut self, data: &[u8]) -> Result<usize, XferError> {
            if let Some(incoming) = &mut self.incoming {
                assert!(data.len() <= self.max_transfer);
                if self.stall_data_out_once {
                    self.stall_data_out_once = false;
                    self.incoming = None;
                    return Err(XferError::Stall);
                }
                if self.time_out_data_out_once {
                    self.time_out_data_out_once = false;
                    return Err(XferError::Timeout);
                }
                assert!(data.len() <= incoming.left);
                if !incoming.discard {
                    self.disk[incoming.at..incoming.at + data.len()].copy_from_slice(data);
                }
                incoming.at += data.len();
                incoming.left -= data.len();
                if incoming.left == 0 {
                    self.incoming = None;
                }
                return Ok(data.len());
            }
            assert_eq!(&data[0..4], &CBW_SIGNATURE.to_le_bytes());
            let mut tag = u32::from_le_bytes(data[4..8].try_into().unwrap());
            let transfer = u32::from_le_bytes(data[8..12].try_into().unwrap()) as usize;
            let lba = u32::from_be_bytes(data[17..21].try_into().unwrap());
            let blocks = u16::from_be_bytes(data[22..24].try_into().unwrap());
            let mut residue = 0;
            let (status, payload): (u8, Vec<u8>) = match data[15] {
                0x00 if self.unit_attention > 0 => {
                    self.unit_attention -= 1;
                    self.sense = (sense_key::UNIT_ATTENTION, 0x28, 0);
                    (1, Vec::new())
                }
                0x00 if self.not_ready > 0 => {
                    self.not_ready -= 1;
                    self.sense = (sense_key::NOT_READY, 0x04, 0x01);
                    (1, Vec::new())
                }
                0x00 => (0, Vec::new()),
                0x03 => {
                    let mut s = std::vec![0u8; 18];
                    s[0] = 0x70;
                    s[2] = self.sense.0;
                    s[12] = self.sense.1;
                    s[13] = self.sense.2;
                    (0, s)
                }
                0x12 => (0, std::vec![0u8; 36]),
                0x25 => {
                    let mut cap = (CAPACITY - 1).to_be_bytes().to_vec();
                    cap.extend((BLOCK as u32).to_be_bytes());
                    (0, cap)
                }
                0x35 => {
                    self.flushes += 1;
                    if self.no_cache {
                        self.sense = (sense_key::ILLEGAL_REQUEST, 0x20, 0);
                    }
                    (u8::from(self.no_cache), Vec::new())
                }
                op @ (0x28 | 0x2a) => {
                    assert_eq!(transfer, usize::from(blocks) * BLOCK);
                    let status = self.io_status(op, lba, blocks);
                    residue = core::mem::take(&mut self.residue_once);
                    let at = lba as usize * BLOCK;
                    if op == 0x2a {
                        self.incoming = Some(Incoming {
                            at,
                            left: transfer,
                            discard: status != 0,
                        });
                        (status, Vec::new())
                    } else if status == 0 {
                        (0, self.disk[at..at + transfer].to_vec())
                    } else {
                        (status, Vec::new())
                    }
                }
                op => panic!("unexpected opcode {op:#x}"),
            };
            if self.bad_tag_once && data[15] == 0x28 {
                self.bad_tag_once = false;
                tag = tag.wrapping_add(1);
            }
            self.pending = payload;
            self.csw = Some(Self::csw(tag, residue, status));
            Ok(data.len())
        }

        fn bulk_in(&mut self, buf: &mut [u8]) -> Result<usize, XferError> {
            assert!(self.incoming.is_none(), "IN during the data OUT stage");
            if buf.len() == 13 && self.pending.is_empty() {
                let c = self.csw.take().expect("CSW requested twice");
                buf.copy_from_slice(&c);
                return Ok(13);
            }
            assert!(buf.len() <= self.max_transfer);
            if self.stall_data_in_once {
                self.stall_data_in_once = false;
                self.pending.clear();
                return Err(XferError::Stall);
            }
            let n = self.pending.len().min(buf.len());
            buf[..n].copy_from_slice(&self.pending[..n]);
            self.pending.clear();
            Ok(n)
        }

        fn clear_halt(&mut self, dir: DataDir) -> Result<(), XferError> {
            self.clears.push(dir);
            Ok(())
        }

        fn reset_recovery(&mut self) -> Result<(), XferError> {
            self.resets += 1;
            self.pending.clear();
            self.incoming = None;
            self.csw = None;
            Ok(())
        }

        fn delay_ms(&mut self, _ms: u32) {
            self.delays += 1;
        }
    }

    fn disk() -> Disk<FakeLun> {
        Disk::probe(FakeLun::new()).unwrap()
    }

    #[test]
    fn probe_retries_unit_attention_then_ready() {
        let mut lun = FakeLun::new();
        lun.unit_attention = 1;

        let mut disk = Disk::probe(lun).unwrap();

        assert_eq!(disk.block_len(), 512);
        assert_eq!(disk.blocks(), u64::from(CAPACITY));
        assert_eq!(disk.transport_mut().delays, 1);
    }

    #[test]
    fn probe_gives_up_after_bounded_not_ready() {
        let mut lun = FakeLun::new();
        lun.not_ready = u32::MAX;

        let err = Disk::probe(lun).err().unwrap();

        assert_eq!(err, Error::NotReady);
    }

    #[test]
    fn read_returns_sector_on_pass() {
        let mut disk = disk();
        let mut buf = [0u8; BLOCK];

        disk.read(0, &mut buf).unwrap();

        assert!(buf.starts_with(SECTOR0_MARK));
    }

    #[test]
    fn read_splits_at_transport_limit() {
        let mut disk = disk();
        let mut buf = [0u8; 8 * BLOCK];

        disk.read(3, &mut buf).unwrap();

        assert_eq!(disk.transport_mut().io, [(0x28, 3, 6), (0x28, 9, 2)]);
        for (i, block) in buf.chunks(BLOCK).enumerate() {
            assert!(block.iter().all(|&b| b == 3 + i as u8), "block {i}");
        }
    }

    #[test]
    fn write_splits_at_transport_limit() {
        let mut disk = disk();
        let data: Vec<u8> = (0..8 * BLOCK).map(|i| (i / 7) as u8).collect();

        disk.write(4, &data).unwrap();

        let lun = disk.transport_mut();
        assert_eq!(lun.io, [(0x2a, 4, 6), (0x2a, 10, 2)]);
        assert_eq!(lun.disk[4 * BLOCK..12 * BLOCK], data);
        assert!(lun.disk[3 * BLOCK..4 * BLOCK].iter().all(|&b| b == 3));
        assert!(lun.disk[12 * BLOCK..13 * BLOCK].iter().all(|&b| b == 12));
    }

    #[test]
    fn write_to_protected_disk_reports_protected() {
        let mut lun = FakeLun::new();
        lun.write_protected = true;
        let mut disk = Disk::probe(lun).unwrap();

        let err = disk.write(4, &[0xaa; BLOCK]).unwrap_err();

        assert_eq!(err, Error::Protected);
        let lun = disk.transport_mut();
        assert_eq!(lun.resets, 0);
        assert!(lun.disk[4 * BLOCK..5 * BLOCK].iter().all(|&b| b == 4));
    }

    #[test]
    fn failed_chunk_stops_the_write() {
        let mut lun = FakeLun::new();
        lun.bad_lba = Some(6);
        let mut disk = Disk::probe(lun).unwrap();

        let err = disk.write(0, &[0xaa; 18 * BLOCK]).unwrap_err();

        assert!(matches!(err, Error::Check(s) if s.key == 0x03));
        assert_eq!(disk.transport_mut().io, [(0x2a, 0, 6), (0x2a, 6, 6)]);
    }

    #[test]
    fn data_out_stall_clears_out_halt_then_reads_csw() {
        let mut disk = disk();
        let lun = disk.transport_mut();
        lun.stall_data_out_once = true;
        lun.residue_once = BLOCK as u32;

        let err = disk.write(0, &[0; BLOCK]).unwrap_err();

        assert_eq!(err, Error::ShortTransfer);
        assert_eq!(disk.transport_mut().clears, [DataDir::Out]);
        assert_eq!(disk.transport_mut().resets, 0);
    }

    /// Without the reset the LUN would store the next CBW as block data.
    #[test]
    fn data_out_timeout_triggers_reset_recovery() {
        let mut disk = disk();
        disk.transport_mut().time_out_data_out_once = true;

        let err = disk.write(4, &[0xaa; BLOCK]).unwrap_err();

        assert_eq!(err, Error::Transport(XferError::Timeout));
        assert_eq!(disk.transport_mut().resets, 1);
        disk.write(5, &[0xbb; BLOCK]).unwrap();
        let lun = disk.transport_mut();
        assert!(lun.disk[4 * BLOCK..5 * BLOCK].iter().all(|&b| b == 4));
        assert!(lun.disk[5 * BLOCK..6 * BLOCK].iter().all(|&b| b == 0xbb));
    }

    #[test]
    fn passed_write_with_residue_is_short() {
        let mut disk = disk();
        disk.transport_mut().residue_once = 1;

        assert_eq!(disk.write(0, &[0; BLOCK]), Err(Error::ShortTransfer));
    }

    #[test]
    fn flush_sends_synchronize_cache() {
        let mut disk = disk();

        disk.flush().unwrap();

        assert_eq!(disk.transport_mut().flushes, 1);
    }

    #[test]
    fn flush_passes_on_a_disk_without_the_command() {
        let mut disk = disk();
        disk.transport_mut().no_cache = true;

        assert_eq!(disk.flush(), Ok(()));
        assert_eq!(disk.transport_mut().flushes, 1);
    }

    #[test]
    fn access_past_the_end_sends_no_command() {
        let mut disk = disk();
        let mut buf = [0u8; 2 * BLOCK];

        assert_eq!(disk.read(CAPACITY - 1, &mut buf), Err(Error::OutOfRange));
        assert_eq!(disk.write(CAPACITY - 1, &buf), Err(Error::OutOfRange));
        assert_eq!(disk.read(u32::MAX, &mut buf), Err(Error::OutOfRange));
        assert!(disk.transport_mut().io.is_empty());
    }

    #[test]
    fn transport_smaller_than_a_block_is_rejected() {
        let mut disk = disk();
        disk.transport_mut().max_transfer = BLOCK - 1;
        let mut buf = [0u8; BLOCK];

        assert_eq!(disk.read(0, &mut buf), Err(Error::BadLength));
    }

    #[test]
    fn phase_error_triggers_reset_recovery() {
        let mut disk = disk();
        disk.transport_mut().phase_error_once = true;
        let mut buf = [0u8; BLOCK];

        let err = disk.read(0, &mut buf).unwrap_err();

        assert_eq!(err, Error::PhaseError);
        assert_eq!(disk.transport_mut().resets, 1);
        assert!(disk.read(0, &mut buf).is_ok());
    }

    #[test]
    fn data_in_stall_clears_in_halt_then_reads_csw() {
        let mut disk = disk();
        disk.transport_mut().stall_data_in_once = true;
        let mut buf = [0u8; BLOCK];

        let err = disk.read(0, &mut buf).unwrap_err();

        assert_eq!(err, Error::ShortTransfer);
        assert_eq!(disk.transport_mut().clears, [DataDir::In]);
        assert_eq!(disk.transport_mut().resets, 0);
    }

    #[test]
    fn csw_tag_mismatch_triggers_reset_recovery() {
        let mut disk = disk();
        disk.transport_mut().bad_tag_once = true;
        let mut buf = [0u8; BLOCK];

        let err = disk.read(0, &mut buf).unwrap_err();

        assert_eq!(err, Error::InvalidCsw);
        assert_eq!(disk.transport_mut().resets, 1);
    }

    #[test]
    fn partial_and_empty_buffers_are_rejected() {
        let mut disk = disk();

        assert_eq!(disk.read(0, &mut [0u8; 100]), Err(Error::BadLength));
        assert_eq!(disk.write(0, &[0u8; 100]), Err(Error::BadLength));
        assert_eq!(disk.write(0, &[]), Err(Error::BadLength));
    }
}
