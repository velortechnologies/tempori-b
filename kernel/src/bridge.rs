//! One request and one reply between a caller that can give up and a server.
//! The caller is single: a request must end before it posts the next one.
use core::sync::atomic::{
    AtomicU64,
    Ordering::{AcqRel, Acquire, Relaxed, Release},
};

const IDLE: u64 = 0;
const POSTED: u64 = 1;
const CLAIMED: u64 = 2;
const REPLIED: u64 = 3;
/// The caller left after the claim. The server still owes a reply.
const ABANDONED: u64 = 4;

pub struct Bridge {
    phase: AtomicU64,
    request: AtomicU64,
    reply: AtomicU64,
}

impl Bridge {
    pub const fn new() -> Self {
        Self {
            phase: AtomicU64::new(IDLE),
            request: AtomicU64::new(0),
            reply: AtomicU64::new(0),
        }
    }

    /// Caller: publishes `request`, unless the server still owes a reply.
    pub fn post(&self, request: u64) -> bool {
        if self.phase.load(Acquire) != IDLE {
            return false;
        }
        self.request.store(request, Relaxed);
        self.phase.store(POSTED, Release);
        true
    }

    /// Caller: takes the reply and frees the bridge.
    pub fn take(&self) -> Option<u64> {
        if self.phase.load(Acquire) != REPLIED {
            return None;
        }
        let reply = self.reply.load(Relaxed);
        self.phase.store(IDLE, Release);
        Some(reply)
    }

    /// Caller: ends the wait. Returns a reply that arrived in the meantime.
    ///
    /// An unclaimed request is withdrawn. A claimed one keeps the bridge busy until its reply.
    pub fn give_up(&self) -> Option<u64> {
        let left = |from, to| {
            self.phase
                .compare_exchange(from, to, AcqRel, Acquire)
                .is_ok()
        };
        if left(POSTED, IDLE) || left(CLAIMED, ABANDONED) {
            return None;
        }
        self.take()
    }

    /// Server: indicates whether a request waits for a claim.
    pub fn posted(&self) -> bool {
        self.phase.load(Acquire) == POSTED
    }

    /// Server: takes the request. The caller can withdraw it before this call.
    pub fn claim(&self) -> Option<u64> {
        self.phase
            .compare_exchange(POSTED, CLAIMED, AcqRel, Acquire)
            .ok()
            .map(|_| self.request.load(Relaxed))
    }

    /// Server: answers the claimed request. Returns `false` if there is none.
    ///
    /// The reply to an abandoned request is discarded, and the bridge is free again.
    pub fn answer(&self, reply: u64) -> bool {
        if self.phase.load(Acquire) == CLAIMED {
            self.reply.store(reply, Relaxed);
            if self
                .phase
                .compare_exchange(CLAIMED, REPLIED, Release, Relaxed)
                .is_ok()
            {
                return true;
            }
        }
        self.phase
            .compare_exchange(ABANDONED, IDLE, Release, Relaxed)
            .is_ok()
    }
}

impl Default for Bridge {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carries_a_request_and_its_reply() {
        let b = Bridge::new();
        assert!(!b.posted() && b.claim().is_none());
        assert!(b.post(7) && b.posted());
        assert_eq!(b.take(), None);
        assert_eq!(b.claim(), Some(7));
        assert!(!b.posted() && b.claim().is_none());
        assert!(b.answer(70));
        assert_eq!(b.take(), Some(70));
        assert!(b.post(8));
    }

    #[test]
    fn withdraws_a_request_that_the_server_did_not_claim() {
        let b = Bridge::new();
        b.post(7);
        assert_eq!(b.give_up(), None);
        assert_eq!(b.claim(), None);
        assert!(b.post(8));
        assert_eq!(b.claim(), Some(8));
    }

    #[test]
    fn discards_the_late_reply_to_an_abandoned_request() {
        let b = Bridge::new();
        b.post(7);
        b.claim();
        assert_eq!(b.give_up(), None);
        assert!(!b.post(8), "the server still owes a reply");
        assert!(b.answer(70), "a late reply is not an error of the server");
        assert_eq!(b.take(), None);
        assert!(b.post(8));
        b.claim();
        b.answer(80);
        assert_eq!(b.take(), Some(80));
    }

    #[test]
    fn keeps_a_reply_that_beats_the_timeout() {
        let b = Bridge::new();
        b.post(7);
        b.claim();
        b.answer(70);
        assert_eq!(b.give_up(), Some(70));
        assert!(b.post(8));
    }

    #[test]
    fn refuses_a_reply_without_a_claim() {
        let b = Bridge::new();
        assert!(!b.answer(1));
        b.post(7);
        assert!(!b.answer(1));
        assert_eq!(b.claim(), Some(7));
        assert!(b.answer(70));
        assert!(!b.answer(1), "one request has one reply");
        assert_eq!(b.take(), Some(70));
    }

    #[test]
    fn never_mixes_replies_when_the_caller_gives_up_at_random() {
        const ROUNDS: u64 = 20_000;
        let b = Bridge::new();
        std::thread::scope(|s| {
            s.spawn(|| {
                loop {
                    let Some(request) = b.claim() else {
                        core::hint::spin_loop();
                        continue;
                    };
                    assert!(b.answer(request * 2));
                    if request == ROUNDS {
                        return;
                    }
                }
            });
            for request in 1..=ROUNDS {
                while !b.post(request) {
                    core::hint::spin_loop();
                }
                let patience = if request == ROUNDS {
                    u64::MAX
                } else {
                    request % 64
                };
                let mut reply = None;
                for _ in 0..patience {
                    reply = b.take();
                    if reply.is_some() {
                        break;
                    }
                }
                if let Some(value) = reply.or_else(|| b.give_up()) {
                    assert_eq!(value, request * 2);
                }
            }
        });
    }
}
