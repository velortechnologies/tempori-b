//! xHCI event ring consumer and producer ring with link-TRB wrap (xHCI §4.9).

use super::Trb;

/// Event Handler Busy bit in `ERDP`.
const ERDP_EHB: u64 = 1 << 3;
/// Size of one TRB in bytes.
const TRB_BYTES: u64 = 16;

/// Consumer side of the event ring. The controller produces; the driver pops.
#[derive(Clone, Copy, Debug)]
pub struct EventRing {
    idx: usize,
    cycle: bool,
    len: usize,
}

impl EventRing {
    /// Creates a ring of `len` TRBs with the consumer cycle state set to 1.
    pub const fn new(len: usize) -> Self {
        Self {
            idx: 0,
            cycle: true,
            len,
        }
    }

    /// Returns the next event if its cycle bit matches, then advances. Toggles the cycle on wrap.
    pub fn pop(&mut self, ring: &[Trb]) -> Option<Trb> {
        let trb = *ring.get(self.idx)?;
        if trb.cycle() != self.cycle {
            return None;
        }
        self.idx += 1;
        if self.idx == self.len {
            self.idx = 0;
            self.cycle = !self.cycle;
        }
        Some(trb)
    }

    /// `ERDP` value for the next dequeue position, with EHB set to clear the busy flag.
    pub fn erdp(&self, ring_bus: u64) -> u64 {
        (ring_bus + self.idx as u64 * TRB_BYTES) | ERDP_EHB
    }
}

/// Producer side of a command or transfer ring. The last slot holds a link TRB.
#[derive(Clone, Copy, Debug)]
pub struct ProducerRing {
    idx: usize,
    cycle: bool,
    len: usize,
}

impl ProducerRing {
    /// Creates a ring of `len` TRBs: `len - 1` data slots plus the link slot.
    pub const fn new(len: usize) -> Self {
        Self {
            idx: 0,
            cycle: true,
            len,
        }
    }

    /// Writes `trb` with the producer cycle bit. After the last data slot it writes the link TRB
    /// (Toggle Cycle set, current cycle) and wraps to slot 0 with the cycle toggled.
    ///
    /// # Panics
    /// Panics when `ring` is shorter than the ring length.
    pub fn push(&mut self, ring: &mut [Trb], mut trb: Trb, ring_bus: u64) {
        trb.d3 = (trb.d3 & !1) | u32::from(self.cycle);
        ring[self.idx] = trb;
        self.idx += 1;
        if self.idx == self.len - 1 {
            ring[self.idx] = Trb::link(ring_bus, self.cycle, true);
            self.idx = 0;
            self.cycle = !self.cycle;
        }
    }

    /// Producer cycle bit to place in the next TRB.
    pub const fn cycle(&self) -> bool {
        self.cycle
    }

    /// Slot the next [`Self::push()`] fills.
    pub const fn index(&self) -> usize {
        self.idx
    }
}

#[cfg(test)]
mod test {
    use super::{EventRing, ProducerRing};
    use crate::xhci::{Trb, trb_type};

    fn ev(cycle: bool) -> Trb {
        let mut t = Trb::zero();
        t.d3 = (trb_type::TRANSFER_EVENT << 10) | u32::from(cycle);
        t
    }

    #[test]
    fn event_ring_wraps_and_toggles_cycle() {
        let mut ring = [ev(true), ev(true), ev(true), ev(false)];
        let mut er = EventRing::new(4);

        for _ in 0..3 {
            assert!(er.pop(&ring).is_some());
        }
        assert!(er.pop(&ring).is_none());
        ring[3] = ev(true);
        assert!(er.pop(&ring).is_some());
        assert!(er.pop(&ring).is_none());
        ring[0] = ev(false);

        assert!(er.pop(&ring).is_some());
        assert_eq!(er.erdp(0x1000) & !0xf, 0x1000 + 16);
        assert_eq!(er.erdp(0x1000) & 0x8, 0x8);
    }

    #[test]
    fn producer_ring_writes_link_and_wraps() {
        let mut ring = [Trb::zero(); 4];
        let mut pr = ProducerRing::new(4);

        for _ in 0..4 {
            pr.push(&mut ring, Trb::zero(), 0x2000);
        }

        assert_eq!(ring[3].trb_type(), trb_type::LINK);
        assert!(ring[3].cycle());
        assert_eq!(ring[3].d0, 0x2000);
        assert!(!ring[0].cycle());
    }

    #[test]
    fn producer_ring_survives_many_wraps() {
        let mut ring = [Trb::zero(); 8];
        let mut pr = ProducerRing::new(8);

        for _ in 0..100 {
            pr.push(&mut ring, Trb::zero(), 0x2000);
        }

        assert_eq!(ring[7].trb_type(), trb_type::LINK);
    }
}
