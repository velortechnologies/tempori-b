//! Bulk-Only Transport command engine and a SCSI disk probe over a [`BulkTransport`].
//!
//! The command rule follows USB Mass Storage Bulk-Only Transport 1.0 §5 and §6.7.
//! `Disk::probe()` runs INQUIRY, a sense-driven TEST UNIT READY loop and READ CAPACITY(10).

use crate::bot::{Cbw, Csw};

/// Largest transfer one [`Disk::read()`] accepts.
const MAX_READ_LEN: usize = 64 * 1024;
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
    /// Logical unit reset or media changed.
    pub const UNIT_ATTENTION: u8 = 0x6;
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
    /// The buffer is empty, not a block multiple, too large, or the block length is zero.
    BadLength,
}

impl From<XferError> for Error {
    fn from(e: XferError) -> Self {
        Self::Transport(e)
    }
}

/// Outcome of one CBW, data stage, CSW sequence.
enum Status {
    Passed(usize),
    Failed,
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
        disk.command(cbw, Some(&mut inquiry))?;
        disk.wait_ready()?;
        let mut cap = [0u8; 8];
        let cbw = Cbw::read_capacity10(disk.next_tag());
        disk.command(cbw, Some(&mut cap))?;
        let last_lba = u32::from_be_bytes([cap[0], cap[1], cap[2], cap[3]]);
        disk.block_len = u32::from_be_bytes([cap[4], cap[5], cap[6], cap[7]]);
        if disk.block_len == 0 {
            return Err(Error::BadLength);
        }
        disk.blocks = u64::from(last_lba) + 1;
        Ok(disk)
    }

    /// Reads `buf.len() / block_len()` blocks from `lba` and returns the byte count.
    pub fn read(&mut self, lba: u32, buf: &mut [u8]) -> Result<usize, Error> {
        let block_len = self.block_len as usize;
        if buf.is_empty() || buf.len() > MAX_READ_LEN || buf.len() % block_len != 0 {
            return Err(Error::BadLength);
        }
        let blocks = (buf.len() / block_len) as u16;
        let cbw = Cbw::read10_blocks(self.next_tag(), lba, blocks, self.block_len);
        self.command(cbw, Some(buf))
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

    fn next_tag(&mut self) -> u32 {
        self.tag = self.tag.wrapping_add(1);
        self.tag
    }

    fn wait_ready(&mut self) -> Result<(), Error> {
        for _ in 0..Self::READY_RETRIES {
            let cbw = Cbw::test_unit_ready(self.next_tag());
            match self.command(cbw, None) {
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

    /// Runs one command. A failed status triggers REQUEST SENSE and yields [`Error::Check`].
    fn command(&mut self, cbw: Cbw, data: Option<&mut [u8]>) -> Result<usize, Error> {
        match self.exec(cbw, data)? {
            Status::Passed(n) => Ok(n),
            Status::Failed => {
                let mut raw = [0u8; SENSE_LEN as usize];
                let cbw = Cbw::request_sense(self.next_tag(), SENSE_LEN);
                match self.exec(cbw, Some(&mut raw))? {
                    Status::Passed(_) => Err(Error::Check(Sense::from(&raw))),
                    Status::Failed => Err(Error::Check(Sense {
                        key: SENSE_KEY_UNKNOWN,
                        asc: 0,
                        ascq: 0,
                    })),
                }
            }
        }
    }

    /// CBW OUT, optional data IN, CSW IN with the recovery rules of BOT §6.7.
    fn exec(&mut self, cbw: Cbw, data: Option<&mut [u8]>) -> Result<Status, Error> {
        let tag = cbw.d_cbw_tag;
        let requested = cbw.d_cbw_data_transfer_length;
        if let Err(e) = self.transport.bulk_out(&cbw.encode()) {
            if e == XferError::Stall {
                self.transport.reset_recovery()?;
            }
            return Err(e.into());
        }

        let mut actual = 0usize;
        if let Some(buf) = data {
            match self.transport.bulk_in(buf) {
                Ok(n) => actual = n,
                Err(XferError::Stall) => self.transport.clear_halt(DataDir::In)?,
                Err(e) => return Err(e.into()),
            }
        }

        let csw = self.read_csw()?;
        if csw.d_csw_tag != tag || csw.d_csw_data_residue > requested {
            self.transport.reset_recovery()?;
            return Err(Error::InvalidCsw);
        }
        match csw.b_csw_status {
            0 => Ok(Status::Passed(actual)),
            1 => Ok(Status::Failed),
            2 => {
                self.transport.reset_recovery()?;
                Err(Error::PhaseError)
            }
            _ => {
                self.transport.reset_recovery()?;
                Err(Error::InvalidCsw)
            }
        }
    }

    /// Reads the CSW. A stall clears the halt and retries once.
    fn read_csw(&mut self) -> Result<Csw, Error> {
        let mut raw = [0u8; Csw::LEN];
        let mut stalled = false;
        loop {
            match self.transport.bulk_in(&mut raw) {
                Ok(n) if n == Csw::LEN => break,
                Ok(_) => {
                    self.transport.reset_recovery()?;
                    return Err(Error::InvalidCsw);
                }
                Err(XferError::Stall) if !stalled => {
                    stalled = true;
                    self.transport.clear_halt(DataDir::In)?;
                }
                Err(e) => {
                    if e == XferError::Stall {
                        self.transport.reset_recovery()?;
                    }
                    return Err(e.into());
                }
            }
        }
        match Csw::decode(&raw) {
            Ok(csw) => Ok(csw),
            Err(_) => {
                self.transport.reset_recovery()?;
                Err(Error::InvalidCsw)
            }
        }
    }
}

#[cfg(test)]
mod test {
    extern crate std;

    use std::vec::Vec;

    use super::{BulkTransport, DataDir, Disk, Error, XferError, sense_key};
    use crate::bot::{CBW_SIGNATURE, CSW_SIGNATURE, SECTOR0_MARK};

    /// Simulates a BOT LUN: decodes each CBW, answers data then CSW.
    struct FakeLun {
        unit_attention: u32,
        not_ready: u32,
        phase_error_once: bool,
        stall_data_in_once: bool,
        bad_tag_once: bool,
        sense: (u8, u8, u8),
        pending: Vec<u8>,
        csw: Option<[u8; 13]>,
        resets: u32,
        clears: u32,
        delays: u32,
    }

    impl FakeLun {
        fn new() -> Self {
            Self {
                unit_attention: 0,
                not_ready: 0,
                phase_error_once: false,
                stall_data_in_once: false,
                bad_tag_once: false,
                sense: (0, 0, 0),
                pending: Vec::new(),
                csw: None,
                resets: 0,
                clears: 0,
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
    }

    impl BulkTransport for FakeLun {
        fn bulk_out(&mut self, data: &[u8]) -> Result<usize, XferError> {
            assert_eq!(&data[0..4], &CBW_SIGNATURE.to_le_bytes());
            let mut tag = u32::from_le_bytes(data[4..8].try_into().unwrap());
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
                0x25 => (0, [0, 0, 0x3f, 0xff, 0, 0, 2, 0].to_vec()),
                0x28 if self.phase_error_once => {
                    self.phase_error_once = false;
                    (2, Vec::new())
                }
                0x28 => {
                    let mut s = std::vec![0u8; 512];
                    s[..SECTOR0_MARK.len()].copy_from_slice(SECTOR0_MARK);
                    (0, s)
                }
                op => panic!("unexpected opcode {op:#x}"),
            };
            if self.bad_tag_once && data[15] == 0x28 {
                self.bad_tag_once = false;
                tag = tag.wrapping_add(1);
            }
            self.pending = payload;
            self.csw = Some(Self::csw(tag, 0, status));
            Ok(data.len())
        }

        fn bulk_in(&mut self, buf: &mut [u8]) -> Result<usize, XferError> {
            if buf.len() == 13 && self.pending.is_empty() {
                let c = self.csw.take().expect("CSW requested twice");
                buf.copy_from_slice(&c);
                return Ok(13);
            }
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

        fn clear_halt(&mut self, _dir: DataDir) -> Result<(), XferError> {
            self.clears += 1;
            Ok(())
        }

        fn reset_recovery(&mut self) -> Result<(), XferError> {
            self.resets += 1;
            self.pending.clear();
            self.csw = None;
            Ok(())
        }

        fn delay_ms(&mut self, _ms: u32) {
            self.delays += 1;
        }
    }

    #[test]
    fn probe_retries_unit_attention_then_ready() {
        let mut lun = FakeLun::new();
        lun.unit_attention = 1;

        let mut disk = Disk::probe(lun).unwrap();

        assert_eq!(disk.block_len(), 512);
        assert_eq!(disk.blocks(), 0x4000);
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
        let mut disk = Disk::probe(FakeLun::new()).unwrap();
        let mut buf = [0u8; 512];

        let n = disk.read(0, &mut buf).unwrap();

        assert_eq!(n, 512);
        assert!(buf.starts_with(SECTOR0_MARK));
    }

    #[test]
    fn phase_error_triggers_reset_recovery() {
        let mut disk = Disk::probe(FakeLun::new()).unwrap();
        disk.transport_mut().phase_error_once = true;
        let mut buf = [0u8; 512];

        let err = disk.read(0, &mut buf).unwrap_err();

        assert_eq!(err, Error::PhaseError);
        assert_eq!(disk.transport_mut().resets, 1);
        assert!(disk.read(0, &mut buf).is_ok());
    }

    #[test]
    fn data_stall_clears_halt_then_reads_csw() {
        let mut disk = Disk::probe(FakeLun::new()).unwrap();
        disk.transport_mut().stall_data_in_once = true;
        let mut buf = [0u8; 512];

        let _ = disk.read(0, &mut buf);

        assert_eq!(disk.transport_mut().clears, 1);
        assert_eq!(disk.transport_mut().resets, 0);
    }

    #[test]
    fn csw_tag_mismatch_triggers_reset_recovery() {
        let mut disk = Disk::probe(FakeLun::new()).unwrap();
        disk.transport_mut().bad_tag_once = true;
        let mut buf = [0u8; 512];

        let err = disk.read(0, &mut buf).unwrap_err();

        assert_eq!(err, Error::InvalidCsw);
        assert_eq!(disk.transport_mut().resets, 1);
    }

    #[test]
    fn read_rejects_partial_block() {
        let mut disk = Disk::probe(FakeLun::new()).unwrap();
        let mut buf = [0u8; 100];

        assert_eq!(disk.read(0, &mut buf), Err(Error::BadLength));
    }
}
