//! Offline, byte-aligned PDO planning. No ESC writes or permission to enter OP.
//! Each direction represents one contiguous Sync Manager per station.
use super::MAX_DATA;
#[derive(Clone, Copy, Debug)]
pub struct Station {
    pub outputs: u16,
    pub inputs: u16,
    /// Set only after verifying LRW support.
    pub lrw: bool,
    pub free_fmmus: u8,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Topology,
    NoImage,
    UnsupportedOverlap,
    NoFmmu,
    Oversized,
    AddressOverflow,
    Count,
    Counter {
        index: usize,
        expected: u16,
        actual: u16,
    },
}
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Lrd = 10,
    Lwr = 11,
    Lrw = 12,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub command: Command,
    pub address: u32,
    pub bytes: u16,
    pub expected: u16,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mapping {
    pub position: u8,
    pub input: bool,
    pub address: u32,
    pub bytes: u16,
}
pub struct Plan<'a> {
    stations: &'a [Station],
    base: u32,
    bytes: u32,
    lrw: bool,
    overlap: bool,
}
impl<'a> Plan<'a> {
    pub fn new(base: u32, stations: &'a [Station]) -> Result<Self, Error> {
        Self::with_overlap(base, stations, false)
    }
    /// Symmetric overlap uses one LRW per node; bytes() remains the host size.
    pub fn with_overlap(base: u32, stations: &'a [Station], overlap: bool) -> Result<Self, Error> {
        if !(1..=255).contains(&stations.len()) {
            return Err(Error::Topology);
        }
        let mut bytes = 0u32;
        let mut lrw = true;
        for s in stations {
            if overlap && (!s.lrw || s.outputs == 0 || s.outputs != s.inputs) {
                return Err(Error::UnsupportedOverlap);
            }
            let need = (s.outputs != 0) as u8 + (s.inputs != 0) as u8;
            if need > s.free_fmmus {
                return Err(Error::NoFmmu);
            }
            if need == 0 {
                continue;
            }
            lrw &= s.lrw;
            for n in [s.outputs, s.inputs] {
                if n as usize > MAX_DATA {
                    return Err(Error::Oversized);
                }
                bytes += u32::from(n);
            }
        }
        if bytes == 0 {
            return Err(Error::NoImage);
        }
        let wire = if overlap { bytes / 2 } else { bytes };
        base.checked_add(wire - 1).ok_or(Error::AddressOverflow)?;
        Ok(Self {
            stations,
            base,
            bytes,
            lrw,
            overlap,
        })
    }
    pub fn bytes(&self) -> u32 {
        self.bytes
    }
    pub fn mappings(&self) -> impl Iterator<Item = Mapping> + '_ {
        let mut offset = 0;
        [false, true]
            .into_iter()
            .flat_map(move |input| {
                self.stations.iter().enumerate().map(move |(position, s)| {
                    (position, input, if input { s.inputs } else { s.outputs })
                })
            })
            .filter(|t| t.2 != 0)
            .map(move |(p, input, bytes)| {
                let logical = if self.overlap && input { offset - self.bytes / 2 } else { offset };
                let address = self.base + logical;
                offset += u32::from(bytes);
                Mapping {
                    position: p as u8,
                    input,
                    address,
                    bytes,
                }
            })
    }
    pub fn segments(&self) -> impl Iterator<Item = Segment> + '_ {
        let mut maps = self.mappings().peekable();
        let command = move |m: &Mapping| {
            if self.lrw {
                Command::Lrw
            } else if m.input {
                Command::Lrd
            } else {
                Command::Lwr
            }
        };
        core::iter::from_fn(move || {
            if self.overlap {
                let m = maps.next()?;
                return (!m.input).then_some(Segment {
                    command: Command::Lrw,
                    address: m.address,
                    bytes: m.bytes,
                    expected: 3,
                });
            }
            let first = maps.peek()?;
            let mut seg = Segment {
                command: command(first),
                address: first.address,
                bytes: 0,
                expected: 0,
            };
            while let Some(m) = maps.peek() {
                if command(m) != seg.command
                    || usize::from(seg.bytes) + usize::from(m.bytes) > MAX_DATA
                {
                    break;
                }
                seg.bytes += m.bytes;
                seg.expected += if seg.command == Command::Lrw && !m.input {
                    2
                } else {
                    1
                };
                maps.next();
            }
            Some(seg)
        })
    }
    /// Counters must already be correlated to frames in this cycle, in plan order.
    pub fn check(&self, counters: &[u16]) -> Result<(), Error> {
        let mut count = 0;
        for (index, s) in self.segments().enumerate() {
            let actual = *counters.get(index).ok_or(Error::Count)?;
            if actual != s.expected {
                return Err(Error::Counter {
                    index,
                    expected: s.expected,
                    actual,
                });
            }
            count += 1;
        }
        if count != counters.len() {
            return Err(Error::Count);
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn station(outputs: u16, inputs: u16) -> Station {
        Station {
            outputs,
            inputs,
            lrw: true,
            free_fmmus: 2,
        }
    }
    #[test]
    fn mixed() {
        let chain = [station(40, 40), station(0, 0), station(0, 8), station(4, 0)];
        let plan = Plan::new(100, &chain).unwrap();
        assert_eq!(plan.bytes(), 92);
        assert!(
            plan.mappings()
                .map(|m| (m.position, m.address, m.input))
                .eq([
                    (0, 100, false),
                    (3, 140, false),
                    (0, 144, true),
                    (2, 184, true)
                ])
        );
        assert_eq!(plan.segments().count(), 1);
        assert_eq!(plan.check(&[6]), Ok(()));
    }
    #[test]
    fn fallback() {
        let chain = [
            station(40, 40),
            Station {
                lrw: false,
                ..station(0, 8)
            },
        ];
        let plan = Plan::new(0, &chain).unwrap();
        assert!(
            plan.segments()
                .map(|s| (s.command, s.bytes))
                .eq([(Command::Lwr, 40), (Command::Lrd, 48)])
        );
        assert_eq!(plan.check(&[1, 2]), Ok(()));
        assert!(matches!(
            plan.check(&[2, 1]),
            Err(Error::Counter { index: 0, .. })
        ));
        assert_eq!(plan.check(&[1]), Err(Error::Count));
        assert_eq!(plan.check(&[1, 2, 0]), Err(Error::Count));
    }
    #[test]
    fn limits() {
        let chain = [station(1486, 1); 255];
        let plan = Plan::new(0, &chain).unwrap();
        assert_eq!(plan.segments().count(), 256);
        assert_eq!(plan.segments().last().unwrap().expected, 255);
        assert!(matches!(
            Plan::new(0, &[station(1, 1); 256]),
            Err(Error::Topology)
        ));
        assert!(matches!(
            Plan::new(0, &[station(1487, 0)]),
            Err(Error::Oversized)
        ));
        assert!(matches!(
            Plan::new(0, &[station(0, 0)]),
            Err(Error::NoImage)
        ));
        assert!(matches!(
            Plan::new(u32::MAX, &[station(1, 1)]),
            Err(Error::AddressOverflow)
        ));
        assert!(matches!(
            Plan::new(
                0,
                &[Station {
                    free_fmmus: 1,
                    ..station(1, 1)
                }]
            ),
            Err(Error::NoFmmu)
        ));
    }
    #[test]
    fn frames() {
        let chain = [station(1486, 4), station(0, 8)];
        let plan = Plan::new(100, &chain).unwrap();
        let mut counts = [0; 2];
        for (i, s) in plan.segments().enumerate() {
            let mut tx = [0; 1514];
            let n = s.bytes as usize;
            let len =
                crate::ec_frame::encode(&mut tx, [2; 6], i as u8, s.command as u8, s.address, n);
            let mut rx = tx;
            rx[26 + n] = 2;
            counts[i] = crate::ec_frame::response(&rx[..len], &tx, n).unwrap();
            rx[18] ^= 1;
            assert_eq!(crate::ec_frame::response(&rx[..len], &tx, n), None);
        }
        assert_eq!(plan.check(&counts), Ok(()));
        counts[1] = 0;
        assert!(matches!(
            plan.check(&counts),
            Err(Error::Counter { index: 1, .. })
        ));
    }
}
