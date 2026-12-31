//! xHCI TRB / ring / capability layout for EL0 (`no_std`).
//!
//! Register programming lives in `usbd`. This module does not touch hardware.

pub mod ext_caps;
pub mod ring;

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
    pub const EINT: u32 = 1 << 3;
    pub const PCD: u32 = 1 << 4;
    pub const CNR: u32 = 1 << 11;
}

/// CRCR low-dword flags (ring pointer in bits 63:6).
pub mod crcr {
    pub const RCS: u64 = 1 << 0;
}

/// PORTSC bits (xHCI §5.4.8).
pub mod portsc {
    pub const CCS: u32 = 1 << 0;
    pub const PED: u32 = 1 << 1;
    pub const PR: u32 = 1 << 4;
    pub const PP: u32 = 1 << 9;
    pub const CSC: u32 = 1 << 17;
    pub const PEC: u32 = 1 << 18;
    pub const WRC: u32 = 1 << 19;
    pub const OCC: u32 = 1 << 20;
    pub const PRC: u32 = 1 << 21;
    pub const PLC: u32 = 1 << 22;
    pub const CEC: u32 = 1 << 23;

    /// RWS bits software may preserve across writes (neutral mask helpers).
    pub const PRESERVE: u32 = 0x0e00_c3e0;

    pub fn speed(portsc: u32) -> u32 {
        (portsc >> 10) & 0xf
    }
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
    pub const EVALUATE_CONTEXT: u32 = 13;
    pub const RESET_ENDPOINT: u32 = 14;
    pub const SET_TR_DEQUEUE: u32 = 16;
    pub const NO_OP_CMD: u32 = 23;
    pub const TRANSFER_EVENT: u32 = 32;
    pub const COMMAND_COMPLETION: u32 = 33;
    pub const PORT_STATUS_CHANGE: u32 = 34;
}

/// Command / transfer completion codes (xHCI §6.4.5).
pub mod trb_cc {
    pub const SUCCESS: u32 = 1;
    pub const STALL_ERROR: u32 = 6;
    pub const SHORT_PACKET: u32 = 13;
}

/// Endpoint context EP Type field values (xHCI §6.2.3).
pub mod ep_type {
    pub const BULK_OUT: u32 = 2;
    pub const CONTROL: u32 = 4;
    pub const BULK_IN: u32 = 6;
    pub const INTERRUPT_IN: u32 = 7;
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

    pub fn enable_slot(cycle: bool) -> Self {
        let mut t = Self::zero();
        let mut ctrl = trb_type::ENABLE_SLOT << 10;
        if cycle {
            ctrl |= 1;
        }
        t.d3 = ctrl;
        t
    }

    /// Disable Slot: frees `slot_id` and ends all its transfers (xHCI §4.6.4).
    pub fn disable_slot(slot_id: u8, cycle: bool) -> Self {
        let mut t = Self::zero();
        t.d3 = (trb_type::DISABLE_SLOT << 10) | u32::from(slot_id) << 24 | u32::from(cycle);
        t
    }

    /// Address Device; `input_ctx` must be 16-byte aligned bus address.
    pub fn address_device(input_ctx: u64, slot_id: u8, cycle: bool) -> Self {
        let mut t = Self::zero();
        t.d0 = input_ctx as u32;
        t.d1 = (input_ctx >> 32) as u32;
        let mut ctrl = trb_type::ADDRESS_DEVICE << 10;
        if cycle {
            ctrl |= 1;
        }
        ctrl |= (slot_id as u32) << 24;
        t.d3 = ctrl;
        t
    }

    pub fn configure_endpoint(input_ctx: u64, slot_id: u8, cycle: bool) -> Self {
        let mut t = Self::zero();
        t.d0 = input_ctx as u32;
        t.d1 = (input_ctx >> 32) as u32;
        let mut ctrl = trb_type::CONFIGURE_ENDPOINT << 10;
        if cycle {
            ctrl |= 1;
        }
        ctrl |= (slot_id as u32) << 24;
        t.d3 = ctrl;
        t
    }

    /// Evaluate Context; `input_ctx` must be a 16-byte aligned bus address.
    pub fn evaluate_context(input_ctx: u64, slot_id: u8, cycle: bool) -> Self {
        let mut t = Self::zero();
        t.d0 = input_ctx as u32;
        t.d1 = (input_ctx >> 32) as u32;
        let mut ctrl = trb_type::EVALUATE_CONTEXT << 10;
        if cycle {
            ctrl |= 1;
        }
        ctrl |= (slot_id as u32) << 24;
        t.d3 = ctrl;
        t
    }

    /// Reset Endpoint for endpoint `dci` of `slot_id`; clears a Halted state (xHCI §4.6.8).
    pub fn reset_endpoint(slot_id: u8, dci: u8, cycle: bool) -> Self {
        let mut t = Self::zero();
        let mut ctrl = trb_type::RESET_ENDPOINT << 10;
        if cycle {
            ctrl |= 1;
        }
        ctrl |= (u32::from(dci) & 0x1f) << 16;
        ctrl |= u32::from(slot_id) << 24;
        t.d3 = ctrl;
        t
    }

    /// Set TR Dequeue Pointer for endpoint `dci`; `ring_bus` is the new dequeue position and
    /// `dcs` its dequeue cycle state (xHCI §4.6.10).
    pub fn set_tr_dequeue(ring_bus: u64, dcs: bool, slot_id: u8, dci: u8, cycle: bool) -> Self {
        let mut t = Self::zero();
        let ptr = (ring_bus & !0xf) | u64::from(dcs);
        t.d0 = ptr as u32;
        t.d1 = (ptr >> 32) as u32;
        let mut ctrl = trb_type::SET_TR_DEQUEUE << 10;
        if cycle {
            ctrl |= 1;
        }
        ctrl |= (u32::from(dci) & 0x1f) << 16;
        ctrl |= u32::from(slot_id) << 24;
        t.d3 = ctrl;
        t
    }

    /// Setup Stage with Immediate Data (`setup` is the 8-byte USB packet).
    /// `trt`: 0=no data, 2=OUT data, 3=IN data.
    pub fn setup_stage(setup: [u8; 8], trt: u32, cycle: bool) -> Self {
        let mut t = Self::zero();
        t.d0 = u32::from_le_bytes(setup[0..4].try_into().unwrap());
        t.d1 = u32::from_le_bytes(setup[4..8].try_into().unwrap());
        t.d2 = 8; // Transfer Length
        let mut ctrl = trb_type::SETUP_STAGE << 10;
        if cycle {
            ctrl |= 1;
        }
        ctrl |= 1 << 6; // IDT
        ctrl |= (trt & 3) << 16;
        t.d3 = ctrl;
        t
    }

    /// Data Stage TRB; `dir_in` sets DIR.
    pub fn data_stage(buf: u64, len: u32, dir_in: bool, cycle: bool, ioc: bool) -> Self {
        let mut t = Self::zero();
        t.d0 = buf as u32;
        t.d1 = (buf >> 32) as u32;
        t.d2 = len & 0x1_ffff;
        let mut ctrl = trb_type::DATA_STAGE << 10;
        if cycle {
            ctrl |= 1;
        }
        if ioc {
            ctrl |= 1 << 5;
        }
        if dir_in {
            ctrl |= 1 << 16;
        }
        t.d3 = ctrl;
        t
    }

    /// Status Stage TRB; `dir_in` sets DIR (IN for no-data / OUT-data status).
    pub fn status_stage(dir_in: bool, cycle: bool, ioc: bool) -> Self {
        let mut t = Self::zero();
        let mut ctrl = trb_type::STATUS_STAGE << 10;
        if cycle {
            ctrl |= 1;
        }
        if ioc {
            ctrl |= 1 << 5;
        }
        if dir_in {
            ctrl |= 1 << 16;
        }
        t.d3 = ctrl;
        t
    }

    /// Normal transfer TRB (bulk / interrupt data).
    pub fn normal(buf: u64, len: u32, cycle: bool, ioc: bool) -> Self {
        let mut t = Self::zero();
        t.d0 = buf as u32;
        t.d1 = (buf >> 32) as u32;
        t.d2 = len & 0x1_ffff;
        let mut ctrl = trb_type::NORMAL << 10;
        if cycle {
            ctrl |= 1;
        }
        if ioc {
            ctrl |= 1 << 5;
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

    pub fn completion_code(&self) -> u32 {
        (self.d2 >> 24) & 0xff
    }

    /// TRB Transfer Length of a Transfer Event: bytes not transferred.
    pub fn residual(&self) -> u32 {
        self.d2 & 0xff_ffff
    }

    /// Port ID of a Port Status Change Event (dword 0 bits 31:24, 1-based).
    pub fn port_id(&self) -> u8 {
        (self.d0 >> 24) as u8
    }

    pub fn slot_id(&self) -> u8 {
        ((self.d3 >> 24) & 0xff) as u8
    }

    /// Endpoint ID (device context index) of a Transfer Event.
    pub fn endpoint_id(&self) -> u8 {
        (self.d3 >> 16 & 0x1f) as u8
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

/// Fixed offsets inside the 16-page USB DMA pool.
///
/// When MaxScratchpads == 0 (typical qemu-xhci), pages from [`pool::DEV_CTX_OFF`]
/// hold device/input contexts, EP rings, and BOT buffers. Scratchpad pages
/// reuse the same region when scratchpads are required — BOT then refuses.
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
    /// First scratchpad buffer page (only when scratchpads > 0).
    pub const SCRATCH_BUF0_OFF: usize = 0x5000;

    /// Output Device Context for slot 1 (32-byte contexts × ~8 entries).
    pub const DEV_CTX_OFF: usize = 0x4000;
    /// Input Context (control + slot + EP contexts).
    pub const INPUT_CTX_OFF: usize = 0x5000;
    /// EP0 transfer ring (root device / MSC when direct).
    pub const EP0_RING_OFF: usize = 0x6000;
    /// Bulk OUT transfer ring (QEMU usb-storage EP2 OUT).
    pub const EP_OUT_RING_OFF: usize = 0x7000;
    /// Bulk IN transfer ring (QEMU usb-storage EP1 IN).
    pub const EP_IN_RING_OFF: usize = 0x8000;
    /// Transfer buffers: CBW / CSW / sector / control data.
    pub const XFER_BUF_OFF: usize = 0x9000;
    /// Second output Device Context (MSC behind hub, or hub if swapped).
    pub const DEV_CTX2_OFF: usize = 0xA000;
    /// Second EP0 transfer ring (device behind hub).
    pub const EP0_RING2_OFF: usize = 0xB000;
    /// Transfer ring of the hub status change endpoint.
    pub const HUB_STATUS_RING_OFF: usize = 0xC000;
}

/// Intra-page offsets inside [`pool::XFER_BUF_OFF`].
pub mod xfer_off {
    /// Command Block Wrapper bounce area.
    pub const CBW: usize = 0;
    /// Command Status Wrapper bounce area.
    pub const CSW: usize = 64;
    /// Control transfer data (up to [`CTRL_LEN`] bytes).
    pub const CTRL: usize = 128;
    pub const CTRL_LEN: usize = 512;
    /// Status change report of the hub.
    pub const HUB_STATUS: usize = CTRL + CTRL_LEN;
    /// Bulk data bounce area (up to [`DATA_LEN`] bytes).
    pub const DATA: usize = 1024;
    pub const DATA_LEN: usize = 3072;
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

/// Context Size flag from HCCPARAMS1 (1 → 64-byte contexts).
pub fn context_size_64(hccparams1: u32) -> bool {
    hccparams1 & (1 << 2) != 0
}

/// PORTSC offset for 1-based port index.
pub fn portsc_offset(op_base: u64, port: u8) -> u64 {
    op_base + op::PORTSC_BASE + (port as u64 - 1) * op::PORTSC_STRIDE
}

/// Byte offset from BAR0 of the first extended capability (HCCPARAMS1 xECP, bits 31:16).
pub fn xecp_offset(hccparams1: u32) -> Option<u64> {
    match hccparams1 >> 16 {
        0 => None,
        dwords => Some(u64::from(dwords) * 4),
    }
}

/// Doorbell register offset from BAR0 for doorbell index `n`.
pub fn doorbell_offset(db_base: u64, n: u8) -> u64 {
    db_base + (n as u64) * 4
}

/// Device Context Index for endpoint number + direction (xHCI §4.5.1).
pub fn dci(ep_num: u8, dir_in: bool) -> u8 {
    if ep_num == 0 {
        1
    } else {
        ep_num * 2 + if dir_in { 1 } else { 0 }
    }
}

/// Endpoint Context Interval of an interrupt endpoint (xHCI §6.2.3.6).
///
/// `speed` is the port speed ID. Full and low speed give `bInterval` in frames of 1 ms, the
/// faster speeds give the exponent plus one.
pub fn interrupt_interval(speed: u32, b_interval: u8) -> u32 {
    match speed {
        1 | 2 => (u32::from(b_interval.max(1)) * 8).ilog2(),
        _ => u32::from(b_interval.clamp(1, 16)) - 1,
    }
}

#[cfg(test)]
mod test {
    use super::{
        ErstEntry, Trb, cap_length, context_size_64, dci, interrupt_interval, max_ports, max_slots,
        trb_cc, trb_type, xecp_offset,
    };

    #[test]
    fn disable_slot_trb() {
        let t = Trb::disable_slot(5, true);

        assert_eq!(t.trb_type(), trb_type::DISABLE_SLOT);
        assert_eq!(t.slot_id(), 5);
        assert!(t.cycle());
    }

    #[test]
    fn transfer_event_names_its_endpoint() {
        let mut t = Trb::zero();
        t.d3 = (trb_type::TRANSFER_EVENT << 10) | (3 << 16) | (7 << 24);

        assert_eq!((t.slot_id(), t.endpoint_id()), (7, 3));
    }

    /// xHCI Table 6-12: the period is `2^interval * 125 us`.
    #[test]
    fn interrupt_interval_by_speed() {
        for (speed, b_interval, want) in [
            (1, 1, 3),
            (2, 10, 6),
            (1, 255, 10),
            (1, 0, 3),
            (3, 12, 11),
            (4, 1, 0),
            (3, 0, 0),
            (3, 200, 15),
        ] {
            assert_eq!(
                interrupt_interval(speed, b_interval),
                want,
                "{speed} {b_interval}"
            );
        }
    }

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
        assert!(!context_size_64(0));
        assert!(context_size_64(1 << 2));
    }

    #[test]
    fn dci_layout() {
        assert_eq!(dci(0, false), 1);
        assert_eq!(dci(2, false), 4); // EP2 OUT (QEMU MSD)
        assert_eq!(dci(1, true), 3); // EP1 IN (QEMU MSD)
    }

    #[test]
    fn evaluate_context_trb() {
        let t = Trb::evaluate_context(0x1_2345_6780, 3, true);

        assert_eq!(t.trb_type(), trb_type::EVALUATE_CONTEXT);
        assert_eq!((t.d0, t.d1), (0x2345_6780, 1));
        assert_eq!(t.slot_id(), 3);
        assert!(t.cycle());
    }

    #[test]
    fn reset_endpoint_trb() {
        let t = Trb::reset_endpoint(2, 3, true);

        assert_eq!(t.trb_type(), trb_type::RESET_ENDPOINT);
        assert_eq!(t.slot_id(), 2);
        assert_eq!((t.d3 >> 16) & 0x1f, 3);
        assert_eq!(t.d3 & (1 << 9), 0);
        assert!(t.cycle());
    }

    #[test]
    fn set_tr_dequeue_trb() {
        let t = Trb::set_tr_dequeue(0x1_0000_2000, true, 2, 4, false);

        assert_eq!(t.trb_type(), trb_type::SET_TR_DEQUEUE);
        assert_eq!((t.d0, t.d1), (0x0000_2001, 1));
        assert_eq!(t.slot_id(), 2);
        assert_eq!((t.d3 >> 16) & 0x1f, 4);
        assert!(!t.cycle());
    }

    #[test]
    fn transfer_event_residual_and_cc() {
        let mut t = Trb::zero();
        t.d2 = (13 << 24) | 480;

        assert_eq!(t.completion_code(), trb_cc::SHORT_PACKET);
        assert_eq!(t.residual(), 480);
    }

    #[test]
    fn psc_event_port_id() {
        let mut t = Trb::zero();
        t.d0 = 5 << 24;
        t.d3 = trb_type::PORT_STATUS_CHANGE << 10;

        assert_eq!(t.port_id(), 5);
    }

    #[test]
    fn xecp_offset_from_hccparams1() {
        assert_eq!(xecp_offset(0x0008_0000), Some(0x20));
        assert_eq!(xecp_offset(0), None);
    }

    #[test]
    fn enable_slot_trb() {
        let t = Trb::enable_slot(true);
        assert_eq!(t.trb_type(), trb_type::ENABLE_SLOT);
        assert!(t.cycle());
    }
}
