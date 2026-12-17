// Device ABI: op in low byte, argument in bits 8..39, exact buffer size above.
pub const INPUT_ONLY: u8 = 0x8a;
pub const SCAN: u8 = 0x80;
pub const STATUS: u8 = 0x81;
pub const SET: u8 = 0x82;
pub const INFO: u8 = 0x83;
pub const UPLOAD: u8 = 0x84;
pub const DOWNLOAD: u8 = 0x85;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum BusState {
    Init = 1,
    PreOp = 2,
    SafeOp = 4,
}
impl TryFrom<u8> for BusState {
    type Error = u64;
    fn try_from(v: u8) -> Result<Self, u64> {
        match v {
            1 => Ok(Self::Init),
            2 => Ok(Self::PreOp),
            4 => Ok(Self::SafeOp),
            _ => Err(8),
        }
    }
}
pub fn allowed(op: u8, a: u32, n: usize) -> bool {
    match op {
        CHAIN_START => a == 0 && n == CONFIG,
        CHAIN_GET => a == 0 && n == HEADER + IMAGE,
        CHAIN_DIAG => a == 0 && n == HEADER,
        CHAIN_PUT_FOR => a == 0 && (17..=IMAGE + 16).contains(&n),
        CHAIN_PUT => a == 0 && (1..=IMAGE).contains(&n),
        CHAIN_STOP => a == 0 && n == 1,
        LONG_READ => a as u8 != 255 && n == SDO_LIMIT + 2,
        LONG_WRITE => a as u8 != 255 && (5..=SDO_LIMIT).contains(&n),
        INPUT_ONLY => a == 0 && n == 45,
        BEGIN | END => a == 0 && n == 1,
        SNAPSHOT => a == 0 && n == 113,
        PUBLISH => a == 0 && n == 44,
        7 => a == 0x01300000 && n == 2, // legacy read-only ecprobe
        SCAN => a == 0 && n == 2,
        STATUS => a < 255 && n == 6,
        INFO => a < 255 && n == 24,
        SET => a <= 255 && BusState::try_from(a as u8).is_ok() && n == 1,
        UPLOAD => a as u8 != 255 && n == 5,
        DOWNLOAD => a as u8 != 255 && (1..=4).contains(&n),
        _ => false,
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Status {
    pub raw: u16,
    pub code: u16,
}
#[derive(Clone, Copy, Debug)]
pub struct Device {
    pub position: u8,
    pub station: u16,
    pub alias: u16,
    pub vendor: u32,
    pub product: u32,
    pub revision: u32,
    pub serial: u32,
    pub protocols: u16,
    pub features: u16,
}
#[cfg(test)]
#[test]
fn no_op_or_raw() {
    for x in 0..=255 {
        assert_eq!(allowed(SET, x, 1), matches!(x, 1 | 2 | 4));
        for n in 0..=16 {
            assert!(
                !allowed(x as u8, 0x1200000, n)
                    || matches!(x as u8, UPLOAD | DOWNLOAD | LONG_WRITE | LONG_READ)
            )
        }
    }
    for c in 0..=14 {
        for a in [0x011f0000, 0x01200000, 0x01210000, 0x10000000] {
            for n in 1..=1486 {
                assert!(!allowed(c, a, n))
            }
        }
    }
    assert!(!allowed(SET, 0x104, 1));
    assert!(!allowed(SET, 4, 2));
    assert!(!allowed(DOWNLOAD, 0, 5));
    assert!(allowed(DOWNLOAD, 0, 4))
}
pub const BEGIN: u8 = 0x86;
pub const SNAPSHOT: u8 = 0x87;
pub const PUBLISH: u8 = 0x88;
pub const END: u8 = 0x89;
#[derive(Debug)]
pub struct ProcessImage {
    pub size: u8,
    pub sequence: u64,
    pub time_ns: u64,
    pub missed: u32,
    pub input: [u8; 44],
    pub output: [u8; 44],
    pub wkc: [u16; 2],
}
impl ProcessImage {
    pub fn decode(b: &[u8; 113]) -> Result<Self, u64> {
        if !matches!(b[112], 32 | 44) {
            return Err(3);
        }
        Ok(ProcessImage {
            size: b[112],
            sequence: u64::from_le_bytes(b[..8].try_into().unwrap()),
            time_ns: u64::from_le_bytes(b[8..16].try_into().unwrap()),
            missed: u32::from_le_bytes(b[16..20].try_into().unwrap()),
            wkc: [
                u16::from_le_bytes([b[20], b[21]]),
                u16::from_le_bytes([b[22], b[23]]),
            ],
            input: b[24..68].try_into().unwrap(),
            output: b[68..112].try_into().unwrap(),
        })
    }
}
#[test]
#[cfg(test)]
fn snapshot_bounds() {
    let mut b = [0; 113];
    b[111] = 55;
    for n in [32, 44] {
        b[112] = n;
        let img = ProcessImage::decode(&b).unwrap();
        assert_eq!(img.size, n);
        assert_eq!(img.output[43], 55)
    }
    b[112] = 45;
    assert!(ProcessImage::decode(&b).is_err())
}

#[cfg(test)]
#[test]
fn only_inputs() {
    assert!(!allowed(INPUT_ONLY, 0, 1));
    assert!(allowed(BEGIN, 0, 1));
    assert!(!allowed(BEGIN, 0, 45));
    assert!(allowed(INPUT_ONLY, 0, 45));
    assert!(!allowed(INPUT_ONLY, 1, 45));
    assert!(!allowed(INPUT_ONLY, 0, 44));
}

pub const CHAIN_START: u8 = 0x90;
pub const CHAIN_GET: u8 = 0x91;
pub const CHAIN_PUT: u8 = 0x92;
pub const CHAIN_STOP: u8 = 0x93;
pub const LONG_READ: u8 = 0x94;
pub const LONG_WRITE: u8 = 0x95;
pub const CHAIN_PUT_FOR: u8 = 0x97;
pub const CHAIN_DIAG: u8 = 0x96;
pub const NODES: usize = 16;
pub const IMAGE: usize = 1486;
pub const HEADER: usize = 48;
pub const RECORD: usize = 21;
pub const CONFIG: usize = 8 + NODES * RECORD;
pub const SDO_LIMIT: usize = 1024;
#[derive(Clone, Copy, Debug, Default)]
pub struct Expected {
    pub identity: [u32; 4], // SII vendor, product, revision, serial
    pub outputs: u16,
    pub inputs: u16,
    pub lrw: bool,
}
impl Expected {
    pub fn encode(&self, b: &mut [u8; RECORD]) {
        for (v, dst) in self.identity.iter().zip(b.chunks_exact_mut(4)) {
            dst.copy_from_slice(&v.to_le_bytes())
        }
        b[16..18].copy_from_slice(&self.outputs.to_le_bytes());
        b[18..20].copy_from_slice(&self.inputs.to_le_bytes());
        b[20] = self.lrw as u8;
    }
    pub fn decode(b: &[u8; RECORD]) -> Result<Self, u64> {
        if b[20] > 1 {
            return Err(8);
        }
        Ok(Self {
            identity: core::array::from_fn(|i| {
                u32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap())
            }),
            outputs: u16::from_le_bytes([b[16], b[17]]),
            inputs: u16::from_le_bytes([b[18], b[19]]),
            lrw: b[20] != 0,
        })
    }
}
#[derive(Clone, Copy, Debug)]
pub struct ChainStatus {
    pub seq: u64,
    pub timestamp_ns: u64,
    pub error: u64,
    pub late_ns: u32,
    pub outputs: u16,
    pub inputs: u16,
    pub measured: [u16; 2],
    pub expected: [u16; 2],
    pub active: bool,
    pub operational: bool,
    pub safe_confirmed: bool,
    pub fault_position: Option<u8>,
    pub dc_diff_ns: u32,
}
impl ChainStatus {
    pub fn decode(b: &[u8; HEADER]) -> Self {
        let w = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
        let q = |i: usize| u64::from_le_bytes(b[i..i + 8].try_into().unwrap());
        Self {
            seq: q(0),
            timestamp_ns: q(8),
            error: q(16),
            late_ns: u32::from_le_bytes(b[24..28].try_into().unwrap()),
            outputs: w(28),
            inputs: w(30),
            measured: [w(32), w(34)],
            expected: [w(36), w(38)],
            active: b[40] != 0,
            operational: b[43] != 0,
            safe_confirmed: b[41] != 0,
            fault_position: (b[42] != 255).then_some(b[42]),
            dc_diff_ns: u32::from_le_bytes(b[44..48].try_into().unwrap()),
        }
    }
}
#[cfg(test)]
#[test]
fn chain_sizes() {
    for n in 0..=2049 {
        assert_eq!(
            allowed(LONG_WRITE, 0x1200000, n),
            (5..=SDO_LIMIT).contains(&n)
        );
        assert_eq!(allowed(LONG_READ, 0, n), n == SDO_LIMIT + 2);
        assert!(!allowed(LONG_READ, 255, n));
        assert!(!allowed(LONG_WRITE, 255, n));
        for op in [
            CHAIN_START,
            CHAIN_GET,
            CHAIN_PUT,
            CHAIN_PUT_FOR,
            CHAIN_STOP,
            CHAIN_DIAG,
        ] {
            assert!(!allowed(op, 1, n));
            if n > IMAGE + HEADER {
                assert!(!allowed(op, 0, n))
            }
        }
    }
}

// Supervisor -> driver routing flags, not device opcodes. Only PID 0 sends these.
pub const BENCH_SESSION:u64=1<<63;
pub const BENCH_STROKE:u64=1<<62;
pub const BENCH_REPLY:u64=1<<63;
