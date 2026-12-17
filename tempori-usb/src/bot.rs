//! USB Mass Storage Bulk-Only Transport (BOT) and minimal SCSI for READ(10).
//! Markers match `scripts/qemu_usb.py` (`TEMPORI-USB-SECTOR0` / `SECTOR1`).

/// Logical block size used by the QEMU smoke image.
pub const SECTOR_SIZE: usize = 512;

/// Known marker at LBA 0 — must match `scripts/qemu_usb.py` `SECTOR0_MARK`.
pub const SECTOR0_MARK: &[u8] = b"TEMPORI-USB-SECTOR0";
/// Known marker at LBA 1 — must match `scripts/qemu_usb.py` `SECTOR1_MARK`.
pub const SECTOR1_MARK: &[u8] = b"TEMPORI-USB-SECTOR1";

pub const CBW_SIGNATURE: u32 = 0x4342_5355; // "USBC" little-endian
pub const CSW_SIGNATURE: u32 = 0x5342_5355; // "USBS" little-endian
pub const READ10_OPCODE: u8 = 0x28;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum ScsiOpcode {
    TestUnitReady = 0x00,
    RequestSense = 0x03,
    Inquiry = 0x12,
    ReadCapacity10 = 0x25,
    Read10 = 0x28,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum BotStatus {
    Passed = 0,
    Failed = 1,
    PhaseError = 2,
}

/// Command Block Wrapper (31 bytes). USB MSC BOT §5.1.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Cbw {
    pub d_cbw_signature: u32,
    pub d_cbw_tag: u32,
    pub d_cbw_data_transfer_length: u32,
    pub bm_cbw_flags: u8,
    pub b_cbw_lun: u8,
    pub b_cbw_cb_length: u8,
    pub cbw_cb: [u8; 16],
}

impl Cbw {
    pub const LEN: usize = 31;
    pub const FLAG_IN: u8 = 0x80;
    pub const FLAG_OUT: u8 = 0x00;

    /// Build a READ(10) CBW for `blocks` sectors starting at `lba`.
    pub fn read10(tag: u32, lba: u32, blocks: u16) -> Self {
        let mut cb = [0u8; 16];
        cb[0] = READ10_OPCODE;
        cb[2..6].copy_from_slice(&lba.to_be_bytes());
        cb[7..9].copy_from_slice(&blocks.to_be_bytes());
        Self {
            d_cbw_signature: CBW_SIGNATURE,
            d_cbw_tag: tag,
            d_cbw_data_transfer_length: (blocks as u32) * (SECTOR_SIZE as u32),
            bm_cbw_flags: Self::FLAG_IN,
            b_cbw_lun: 0,
            b_cbw_cb_length: 10,
            cbw_cb: cb,
        }
    }

    /// TEST UNIT READY (no data stage).
    pub fn test_unit_ready(tag: u32) -> Self {
        Self {
            d_cbw_signature: CBW_SIGNATURE,
            d_cbw_tag: tag,
            d_cbw_data_transfer_length: 0,
            bm_cbw_flags: Self::FLAG_OUT,
            b_cbw_lun: 0,
            b_cbw_cb_length: 6,
            cbw_cb: [0u8; 16],
        }
    }

    /// REQUEST SENSE (data IN, typically 18 bytes).
    pub fn request_sense(tag: u32, alloc_len: u8) -> Self {
        let mut cb = [0u8; 16];
        cb[0] = ScsiOpcode::RequestSense as u8;
        cb[4] = alloc_len;
        Self {
            d_cbw_signature: CBW_SIGNATURE,
            d_cbw_tag: tag,
            d_cbw_data_transfer_length: alloc_len as u32,
            bm_cbw_flags: Self::FLAG_IN,
            b_cbw_lun: 0,
            b_cbw_cb_length: 6,
            cbw_cb: cb,
        }
    }

    pub fn encode(self) -> [u8; Self::LEN] {
        let mut b = [0u8; Self::LEN];
        b[0..4].copy_from_slice(&self.d_cbw_signature.to_le_bytes());
        b[4..8].copy_from_slice(&self.d_cbw_tag.to_le_bytes());
        b[8..12].copy_from_slice(&self.d_cbw_data_transfer_length.to_le_bytes());
        b[12] = self.bm_cbw_flags;
        b[13] = self.b_cbw_lun;
        b[14] = self.b_cbw_cb_length;
        b[15..31].copy_from_slice(&self.cbw_cb);
        b
    }
}

/// Command Status Wrapper (13 bytes). USB MSC BOT §5.2.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Csw {
    pub d_csw_signature: u32,
    pub d_csw_tag: u32,
    pub d_csw_data_residue: u32,
    pub b_csw_status: u8,
}

impl Csw {
    pub const LEN: usize = 13;

    pub fn decode(b: &[u8; Self::LEN]) -> Result<Self, u64> {
        let sig = u32::from_le_bytes(b[0..4].try_into().unwrap());
        if sig != CSW_SIGNATURE {
            return Err(5);
        }
        Ok(Self {
            d_csw_signature: sig,
            d_csw_tag: u32::from_le_bytes(b[4..8].try_into().unwrap()),
            d_csw_data_residue: u32::from_le_bytes(b[8..12].try_into().unwrap()),
            b_csw_status: b[12],
        })
    }

    pub fn passed(&self, tag: u32) -> bool {
        self.d_csw_tag == tag && self.b_csw_status == BotStatus::Passed as u8
    }
}

/// True if `sector` starts with the LBA0 smoke marker (NUL-padded remainder OK).
pub fn sector0_matches(sector: &[u8]) -> bool {
    sector.len() >= SECTOR0_MARK.len() && sector.starts_with(SECTOR0_MARK)
}

#[cfg(test)]
mod test {
    use super::{
        CBW_SIGNATURE, Cbw, Csw, READ10_OPCODE, SECTOR_SIZE, SECTOR0_MARK, sector0_matches,
    };

    #[test]
    fn read10_cbw_layout() {
        let cbw = Cbw::read10(0x11, 0, 1);
        let b = cbw.encode();
        assert_eq!(&b[0..4], &CBW_SIGNATURE.to_le_bytes());
        assert_eq!(b[12], Cbw::FLAG_IN);
        assert_eq!(b[14], 10);
        assert_eq!(b[15], READ10_OPCODE);
        assert_eq!(&b[17..21], &0u32.to_be_bytes());
        assert_eq!(&b[22..24], &1u16.to_be_bytes());
        assert_eq!(cbw.d_cbw_data_transfer_length, SECTOR_SIZE as u32);
    }

    #[test]
    fn sector0_marker_matches_qemu_usb() {
        let mut sector = [0u8; SECTOR_SIZE];
        sector[..SECTOR0_MARK.len()].copy_from_slice(SECTOR0_MARK);
        assert!(sector0_matches(&sector));
        assert!(!sector0_matches(b"nope"));
    }

    #[test]
    fn csw_decode_rejects_bad_sig() {
        let mut b = [0u8; Csw::LEN];
        b[0..4].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(Csw::decode(&b), Err(5));
    }
}
