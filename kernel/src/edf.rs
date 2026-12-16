//! Single-core EDF selection for Pi RT modes. Slot zero is idle, never a peer.
#[derive(Clone, Copy)]
pub enum Event {
    Tick,
    Yield(usize),
    Sleep(usize),
}

/// A missing deadline denotes a non-runnable slot. Inspect each slot at most once.
#[inline]
pub fn select(
    count: usize,
    event: Event,
    deadline: impl Fn(usize) -> Option<u64>,
) -> Option<usize> {
    let excluded = match event {
        Event::Tick => None,
        Event::Yield(i) | Event::Sleep(i) => Some(i),
    };
    (1..count)
        .filter(|&i| Some(i) != excluded)
        .filter_map(|i| deadline(i).map(|d| (d, i)))
        .min()
        .map(|(_, i)| i)
        .or_else(|| {
            if let Event::Yield(i) = event {
                // Yield is voluntary: stay on CPU when no other worker can run.
                return Some(i);
            }
            if count == 0 || excluded == Some(0) {
                return None;
            }
            deadline(0).map(|_| 0)
        })
}

#[cfg(test)]
mod tests {
    use super::{Event::*, select};

    #[test]
    fn idle_never_beats_a_worker() {
        for idle in [0, u64::MAX] {
            let slots = [Some(idle), None, Some(u64::MAX)];
            assert_eq!(select(3, Tick, |i| slots[i]), Some(2));
            assert_eq!(select(3, Yield(0), |i| slots[i]), Some(2));
        }
    }

    #[test]
    fn only_worker_can_yield_but_must_leave_on_sleep() {
        let slots = [Some(u64::MAX), Some(9), None];
        assert_eq!(select(3, Yield(1), |i| slots[i]), Some(1));
        assert_eq!(select(3, Sleep(1), |i| slots[i]), Some(0));
        assert_eq!(select(3, Tick, |_| None), None);
    }

    #[test]
    fn earliest_deadline_then_lowest_worker_id() {
        let slots = [Some(u64::MAX), Some(42), Some(7), Some(7)];
        assert_eq!(select(4, Tick, |i| slots[i]), Some(2));
        assert_eq!(select(4, Yield(2), |i| slots[i]), Some(3));
        assert_eq!(select(4, Sleep(2), |i| slots[i]), Some(3));
    }
}
