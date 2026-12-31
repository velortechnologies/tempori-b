//! Port registers with write-1-to-clear change bits (xHCI `PORTSC`, DWC2 `HPRT0`).

/// Bound for a port that changes without end.
const TRIES: usize = 8;

/// State of a port after its change bits were cleared.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Taken {
    /// Last register value.
    pub status: u32,
    /// Every change bit that was set.
    pub changes: u32,
}

/// Clears the change bits in `mask` and returns them with a status that is not older.
pub fn take_changes(mask: u32, mut read: impl FnMut() -> u32, mut clear: impl FnMut(u32)) -> Taken {
    let mut changes = 0;
    let mut status = read();
    for _ in 0..TRIES {
        let set = status & mask;
        if set == 0 {
            break;
        }
        changes |= set;
        clear(status);
        // The port can change between the read and the clear. That change sets no new bit.
        status = read();
    }
    Taken { status, changes }
}

#[cfg(test)]
mod test {
    use super::{Taken, take_changes};
    use core::cell::Cell;

    const CONNECTED: u32 = 1;
    const CHANGED: u32 = 1 << 1;

    #[test]
    fn change_between_read_and_clear_shows_in_the_status() {
        let port = Cell::new(CHANGED);
        let mut reads = 0;

        let taken = take_changes(
            CHANGED,
            || {
                reads += 1;
                let seen = port.get();
                // A device connects right after the first read. The change bit is set already.
                if reads == 1 {
                    port.set(CONNECTED | CHANGED);
                }
                seen
            },
            |seen| port.set(port.get() & !(seen & CHANGED)),
        );

        let expected = Taken {
            status: CONNECTED,
            changes: CHANGED,
        };
        assert_eq!(taken, expected);
    }

    #[test]
    fn quiet_port_gets_no_write() {
        let taken = take_changes(CHANGED, || CONNECTED, |_| panic!("write to a quiet port"));

        assert_eq!(taken.changes, 0);
    }

    #[test]
    fn stuck_change_bit_does_not_hang() {
        let taken = take_changes(CHANGED, || CHANGED, |_| {});

        assert_eq!(taken.changes, CHANGED);
    }
}
