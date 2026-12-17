//! xHCI TRB / ring / capability layout for EL0 (`no_std`).
//!
//! Register programming goes through [`crate::driver::UsbHost`] mediated MMIO
//! and the pinned DMA pool (`bus_addr`). This module does not touch hardware.

/// Bytes per Transfer Request Block (xHCI §4.11).
pub const TRB_SIZE: usize = 16;
/// Default ring depth used by usbd bring-up (one page / 16 bytes).
pub const RING_TRBS: usize = 256;

/// Capability register offsets from BAR0 (xHCI §5.3).
pub mod cap {
    pub const CAPLENGTH: u64 = 0x00;
    pub const HCSPARAMS1: u64 = 0x04;
    pub const HCSPARAMS2: u64 = 0x08;
    pub const HCCPARAMS1: u64 = 0x10;
    pub const DBOFF: u64 = 0x14;
    pub const RTSOFF: u64 = 0x18;
}

/// Operational register offsets relative to CAPLENGTH (xHCI §5.4).
pub mod op {
    pub const USBCMD: u64 = 0x00;
    pub const USBSTS: u64 = 0x04;
    pub const PAGESIZE: u64 = 0x08;
    pub const CRCR: u64 = 0x18;
    pub const DCBAAP: u64 = 0x30;
    pub const CONFIG: u64 = 0x38;
    pub const PORTSC_BASE: u64 = 0x400;
    pub const PORTSC_STRIDE: u64 = 0x10;
}

/// USBCMD bits.
pub mod usbcmd {
    pub const RS: u32 = 1 << 0;
    pub const HCRST: u32 = 1 << 1;
    pub const INTE: u32 = 1 << 2;
}

/// USBSTS bits.
pub mod usbsts {
    pub const HCH: u32 = 1 << 0;
    pub const CNR: u32 = 1 << 11;
}

/// CRCR low-dword flags (ring pointer in bits 63:6).
pub mod crcr {
    pub const RCS: u64 = 1 << 0;
}

/// TRB type field (bits 15:10 of dword 3).
pub mod trb_type {
    pub const NORMAL: u32 = 1;
    pub const SETUP_STAGE: u32 = 2;
    pub const DATA_STAGE: u32 = 3;
    pub const STATUS_STAGE: u32 = 4;
    pub const LINK: u32 = 6;
    pub const EVENT_DATA: u32 = 7;
    pub const ENABLE_SLOT: u32 = 9;
    pub const DISABLE_SLOT: u32 = 10;
    pub const ADDRESS_DEVICE: u32 = 11;
    pub const CONFIGURE_ENDPOINT: u32 = 12;
    pub const NO_OP_CMD: u32 = 23;
    pub const TRANSFER_EVENT: u32 = 32;
    pub const COMMAND_COMPLETION: u32 = 33;
    pub const PORT_STATUS_CHANGE: u32 = 34;
}

/// One 16-byte TRB (little-endian fields as four dwords).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C, align(16))]
pub struct Trb {
    pub d0: u32,
    pub d1: u32,
    pub d2: u32,
    pub d3: u32,
}

impl Trb {
    pub const fn zero() -> Self {
        Self {
            d0: 0,
            d1: 0,
            d2: 0,
            d3: 0,
        }
    }

    /// Link TRB that wraps a ring; `toggle` sets Toggle Cycle (TC).
    pub fn link(next_bus: u64, cycle: bool, toggle: bool) -> Self {
        let mut t = Self::zero();
        t.d0 = next_bus as u32;
        t.d1 = (next_bus >> 32) as u32;
        let mut ctrl = trb_type::LINK << 10;
        if cycle {
            ctrl |= 1;
        }
        if toggle {
            ctrl |= 1 << 1; // TC
        }
        t.d3 = ctrl;
        t
    }

    /// No-Op command TRB (command ring).
    pub fn no_op_cmd(cycle: bool) -> Self {
        let mut t = Self::zero();
        let mut ctrl = trb_type::NO_OP_CMD << 10;
        if cycle {
            ctrl |= 1;
        }
        t.d3 = ctrl;
        t
    }

    pub fn cycle(&self) -> bool {
        self.d3 & 1 != 0
    }

    pub fn trb_type(&self) -> u32 {
        (self.d3 >> 10) & 0x3f
    }

    pub fn encode(self) -> [u8; TRB_SIZE] {
        let mut b = [0u8; TRB_SIZE];
        b[0..4].copy_from_slice(&self.d0.to_le_bytes());
        b[4..8].copy_from_slice(&self.d1.to_le_bytes());
        b[8..12].copy_from_slice(&self.d2.to_le_bytes());
        b[12..16].copy_from_slice(&self.d3.to_le_bytes());
        b
    }

    pub fn decode(b: &[u8; TRB_SIZE]) -> Self {
        Self {
            d0: u32::from_le_bytes(b[0..4].try_into().unwrap()),
            d1: u32::from_le_bytes(b[4..8].try_into().unwrap()),
            d2: u32::from_le_bytes(b[8..12].try_into().unwrap()),
            d3: u32::from_le_bytes(b[12..16].try_into().unwrap()),
        }
    }
}

/// Event Ring Segment Table entry (xHCI §6.5) — 16 bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C, align(16))]
pub struct ErstEntry {
    pub base_lo: u32,
    pub base_hi: u32,
    pub size: u32,
    pub reserved: u32,
}

impl ErstEntry {
    pub fn new(segment_bus: u64, trb_count: u32) -> Self {
        Self {
            base_lo: segment_bus as u32,
            base_hi: (segment_bus >> 32) as u32,
            size: trb_count,
            reserved: 0,
        }
    }

    pub fn encode(self) -> [u8; 16] {
        let mut b = [0u8; 16];
        b[0..4].copy_from_slice(&self.base_lo.to_le_bytes());
        b[4..8].copy_from_slice(&self.base_hi.to_le_bytes());
        b[8..12].copy_from_slice(&self.size.to_le_bytes());
        b[12..16].copy_from_slice(&self.reserved.to_le_bytes());
        b
    }
}

/// Fixed offsets inside the 16-page USB DMA pool for bring-up rings.
pub mod pool {
    /// Device Context Base Address Array (64-bit pointers).
    pub const DCBAA_OFF: usize = 0;
    /// Command ring (256 TRBs).
    pub const CMD_RING_OFF: usize = 0x1000;
    /// Event ring segment 0 (256 TRBs).
    pub const EVT_RING_OFF: usize = 0x2000;
    /// Event Ring Segment Table (one entry).
    pub const ERST_OFF: usize = 0x3000;
    /// Scratchpad buffer array (64-bit pointers) if HC requests buffers.
    pub const SCRATCH_ARRAY_OFF: usize = 0x4000;
    /// First scratchpad / device-context page.
    pub const SCRATCH_BUF0_OFF: usize = 0x5000;
}

/// Interrupter 0 register offsets relative to Runtime base (xHCI §5.5.2).
pub mod rt {
    pub const IMAN: u64 = 0x20;
    pub const IMOD: u64 = 0x24;
    pub const ERSTSZ: u64 = 0x28;
    pub const ERSTBA: u64 = 0x30;
    pub const ERDP: u64 = 0x38;
}

/// Extract CAPLENGTH byte from the dword at BAR0+0.
pub fn cap_length(cap0: u32) -> u64 {
    (cap0 & 0xff) as u64
}

/// MaxSlots from HCSPARAMS1.
pub fn max_slots(hcsparams1: u32) -> u32 {
    hcsparams1 & 0xff
}

/// MaxPorts from HCSPARAMS1.
pub fn max_ports(hcsparams1: u32) -> u32 {
    (hcsparams1 >> 24) & 0xff
}

/// Max Scratchpad Bufs from HCSPARAMS2 (hi 5 + lo 5).
pub fn max_scratchpads(hcsparams2: u32) -> u32 {
    let hi = (hcsparams2 >> 21) & 0x1f;
    let lo = (hcsparams2 >> 27) & 0x1f;
    (hi << 5) | lo
}

/// PORTSC offset for 1-based port index.
pub fn portsc_offset(op_base: u64, port: u8) -> u64 {
    op_base + op::PORTSC_BASE + (port as u64 - 1) * op::PORTSC_STRIDE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trb_link_layout() {
        let t = Trb::link(0x1000, true, true);
        assert_eq!(t.d0, 0x1000);
        assert_eq!(t.trb_type(), trb_type::LINK);
        assert!(t.cycle());
        assert_eq!(t.d3 & (1 << 1), 1 << 1);
        let b = t.encode();
        assert_eq!(Trb::decode(&b), t);
    }

    #[test]
    fn erst_entry_encode() {
        let e = ErstEntry::new(0x2_0000, 256);
        let b = e.encode();
        assert_eq!(&b[0..4], &0x2_0000u32.to_le_bytes());
        assert_eq!(&b[8..12], &256u32.to_le_bytes());
    }

    #[test]
    fn cap_helpers() {
        assert_eq!(cap_length(0x0100_0020), 0x20);
        assert_eq!(max_slots(0x0400_0040), 0x40);
        assert_eq!(max_ports(0x0400_0040), 4);
    }
}
