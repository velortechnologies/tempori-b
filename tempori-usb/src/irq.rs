//! IRQ-driven completion loop shared by the xHCI and DWC2 backends.

/// Why a completion wait ended without a completion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WaitError {
    /// No IRQ and no completion before the deadline.
    Watchdog,
    /// The host lease call failed with this code.
    Host(u64),
}

impl From<WaitError> for u64 {
    fn from(e: WaitError) -> Self {
        match e {
            WaitError::Watchdog => 6,
            WaitError::Host(code) => code,
        }
    }
}

/// Controller interrupt line as the driver sees it.
pub trait Irq {
    /// Blocks until the controller IRQ fires or `deadline_ns` passes. Returns the event sequence.
    fn wait(&mut self, deadline_ns: u64) -> Result<u64, WaitError>;

    /// Re-arms the line after the device source is cleared.
    fn ack(&mut self, event: u64) -> Result<(), WaitError>;

    /// Monotonic time in nanoseconds.
    fn now_ns(&self) -> u64;
}

/// Runs `poll` until it yields a value. Between polls it blocks for the IRQ, runs `service` to
/// clear the device source and acks the line. The deadline is a watchdog, not the wake source.
pub fn complete_with<I: Irq, T>(
    irq: &mut I,
    deadline_ns: u64,
    mut poll: impl FnMut() -> Option<T>,
    mut service: impl FnMut(),
) -> Result<T, WaitError> {
    loop {
        if let Some(v) = poll() {
            return Ok(v);
        }
        if irq.now_ns() >= deadline_ns {
            return Err(WaitError::Watchdog);
        }
        let seq = match irq.wait(deadline_ns) {
            Ok(seq) => seq,
            // A completion may land between the last poll and the deadline.
            Err(WaitError::Watchdog) => return poll().ok_or(WaitError::Watchdog),
            Err(e) => return Err(e),
        };
        service();
        irq.ack(seq)?;
    }
}

/// Like [`complete_with()`], but blocks for an IRQ before the first poll.
///
/// Use it for status that changes only when the controller raises an interrupt. A stale
/// interrupt from an earlier completion costs one extra loop, never a lost wake.
pub fn complete_after_irq<I: Irq, T>(
    irq: &mut I,
    deadline_ns: u64,
    mut poll: impl FnMut() -> Option<T>,
    mut service: impl FnMut(),
) -> Result<T, WaitError> {
    loop {
        let seq = match irq.wait(deadline_ns) {
            Ok(seq) => seq,
            Err(WaitError::Watchdog) => return poll().ok_or(WaitError::Watchdog),
            Err(e) => return Err(e),
        };
        service();
        irq.ack(seq)?;
        if let Some(v) = poll() {
            return Ok(v);
        }
    }
}

#[cfg(test)]
mod test {
    extern crate std;

    use core::cell::Cell;

    use super::{Irq, WaitError, complete_after_irq, complete_with};

    struct FakeIrq {
        fires: u32,
        acks: u32,
        waits: u32,
        t: Cell<u64>,
    }

    impl Irq for FakeIrq {
        fn wait(&mut self, deadline_ns: u64) -> Result<u64, WaitError> {
            self.waits += 1;
            if self.fires == 0 {
                self.t.set(deadline_ns);
                return Err(WaitError::Watchdog);
            }
            self.fires -= 1;
            Ok(u64::from(self.waits))
        }

        fn ack(&mut self, _event: u64) -> Result<(), WaitError> {
            self.acks += 1;
            Ok(())
        }

        fn now_ns(&self) -> u64 {
            self.t.get()
        }
    }

    fn fake(fires: u32) -> FakeIrq {
        FakeIrq {
            fires,
            acks: 0,
            waits: 0,
            t: Cell::new(0),
        }
    }

    #[test]
    fn ready_event_needs_no_wait() {
        let mut irq = fake(0);

        let r = complete_with(&mut irq, 100, || Some(7), || ());

        assert_eq!(r, Ok(7));
        assert_eq!(irq.waits, 0);
    }

    #[test]
    fn irq_then_event_services_and_acks() {
        let mut irq = fake(1);
        let mut seen = 0;
        let mut serviced = 0;

        let r = complete_with(
            &mut irq,
            100,
            || {
                seen += 1;
                (seen > 1).then_some(5)
            },
            || serviced += 1,
        );

        assert_eq!(r, Ok(5));
        assert_eq!((irq.waits, irq.acks, serviced), (1, 1, 1));
    }

    #[test]
    fn silent_controller_hits_watchdog() {
        let mut irq = fake(0);

        let r: Result<u8, _> = complete_with(&mut irq, 100, || None, || ());

        assert_eq!(r, Err(WaitError::Watchdog));
    }

    #[test]
    fn irq_first_waits_before_polling() {
        let mut irq = fake(1);
        let mut polls = 0;

        let r = complete_after_irq(
            &mut irq,
            100,
            || {
                polls += 1;
                Some(9)
            },
            || (),
        );

        assert_eq!(r, Ok(9));
        assert_eq!((irq.waits, irq.acks, polls), (1, 1, 1));
    }

    #[test]
    fn irq_first_silent_controller_hits_watchdog() {
        let mut irq = fake(0);

        let r: Result<u8, _> = complete_after_irq(&mut irq, 100, || None, || ());

        assert_eq!(r, Err(WaitError::Watchdog));
    }
}
