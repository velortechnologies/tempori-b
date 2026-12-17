#![no_std]
//! Transport-independent CiA 402 state observer and bounded session.
//! No fault reset, homing, auto-rearm or hardware safety function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    NotReady,
    Disabled,
    Ready,
    Switched,
    Enabled,
    QuickStop,
    FaultReaction,
    Fault,
    Invalid,
}
use State::*;
pub fn decode(sw: u16) -> State {
    match sw & 0x4f {
        0 => NotReady,
        0x40 => Disabled,
        15 => FaultReaction,
        8 => Fault,
        _ => match sw & 0x6f {
            0x21 => Ready,
            0x23 => Switched,
            0x27 => Enabled,
            7 => QuickStop,
            _ => Invalid,
        },
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Unexpected(State),
    Timeout,
    Latched,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Cold,
    Shutdown,
    Switch,
    Enable,
    Running,
    Disabling,
    Stopped,
    Tripped,
}
pub struct Session {
    phase: Phase,
    waited: u16,
    limit: u16,
}
impl Session {
    pub fn new(limit: u16) -> Self {
        Self {
            phase: Phase::Cold,
            waited: 0,
            limit,
        }
    }
    pub fn phase(&self) -> Phase {
        self.phase
    }
    /// One explicit commissioning session. Transport owns clock and stop fallback.
    pub fn step(&mut self, sw: u16, stop: bool) -> Result<u16, Error> {
        use Phase::*;
        let old = self.phase;
        let state = decode(sw);
        self.phase = Tripped;
        if old == Tripped {
            return Err(Error::Latched);
        }
        let (next, cw) = if stop || matches!(old, Disabling | Stopped) {
            match state {
                Disabled => (Stopped, 0),
                Ready | Switched | Enabled if old != Stopped => (Disabling, 0),
                _ => return Err(Error::Unexpected(state)),
            }
        } else {
            match (old, state) {
                (Cold | Shutdown, Disabled) => (Shutdown, 6),
                (Shutdown | Switch, Ready) => (Switch, 7),
                (Switch | Enable, Switched) => (Enable, 15),
                (Enable | Running, Enabled) => (Running, 15),
                _ => return Err(Error::Unexpected(state)),
            }
        };
        if old != next {
            self.waited = 0;
        }
        if !matches!(next, Running | Stopped) {
            if self.waited >= self.limit {
                return Err(Error::Timeout);
            }
            self.waited += 1;
        }
        self.phase = next;
        Ok(cw)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn states() {
        for (sw, s) in [
            (0, NotReady),
            (0x1240, Disabled),
            (0x21, Ready),
            (0x23, Switched),
            (0x1237, Enabled),
            (7, QuickStop),
            (15, FaultReaction),
            (8, Fault),
            (3, Invalid),
        ] {
            assert_eq!(decode(sw), s);
        }
    }
    #[test]
    fn session() {
        let mut m = Session::new(4);
        for (sw, cw) in [(64, 6), (33, 7), (35, 15), (39, 15)] {
            assert_eq!(m.step(sw, false), Ok(cw));
        }
        assert_eq!(m.step(39, true), Ok(0));
        assert_eq!(m.step(64, false), Ok(0));
        assert_eq!(m.phase(), Phase::Stopped);
    }
    #[test]
    fn faults_latch() {
        for sw in [0x1237, 7, 8, 15, 0, 3] {
            let mut m = Session::new(2);
            assert!(m.step(sw, false).is_err());
            assert_eq!(m.step(64, false), Err(Error::Latched));
        }
        let mut m = Session::new(1);
        m.step(64, false).unwrap();
        assert_eq!(m.step(64, false), Err(Error::Timeout));
    }
}
