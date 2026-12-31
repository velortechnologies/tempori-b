//! Fixed boot ABI: 0 commands, 1 events, 2 process image, 3 mailbox.
#[cfg(not(test))]
use super::Selector;
#[cfg(not(test))]
use super::caps::invoke;
use core::sync::atomic::{AtomicU64 as A, Ordering::*};
#[path = "../tempori-bare-sdk/src/pages.rs"]
mod pages;
use pages::Pages;
pub struct Client(Pages);
#[cfg(test)]
#[path = "../tempori-bare-sdk/src/lib.rs"]
mod payload;
#[cfg(not(test))]
pub fn grant(cpu: u64, pid: u64) -> Result<(), u64> {
    invoke(Selector::BARE_GRANT, cpu, pid, 0).map(|_| ())
}
impl Client {
    #[cfg(not(test))]
    pub fn attach(cpu: u64) -> Result<Self, u64> {
        invoke(Selector::BARE_ATTACH, cpu, 0, 0).map(|v| Self(Pages(v as *mut A)))
    }
    pub fn try_send(&mut self, id: u8, v: u64) -> Result<(), u64> {
        if id != 0 {
            return Err(3);
        }
        self.0.push(512, v)
    }
    pub fn try_recv(&mut self, id: u8) -> Option<u64> {
        if id != 1 {
            return None;
        }
        self.0.pop(576)
    }
    pub fn heartbeat(&self) -> u64 {
        self.0.at(1).load(Acquire)
    }
    pub fn set_mailbox(&mut self, v: u64) {
        self.0.at(656).store(v, Release)
    }
    pub fn snapshot(&self) -> Option<[u64; 8]> {
        let seq = self.0.at(640);
        let n = seq.load(SeqCst);
        if n == 0 || n & 1 != 0 {
            return None;
        }
        let data = core::array::from_fn(|i| self.0.at(641 + i).load(SeqCst));
        (seq.load(SeqCst) == n).then_some(data)
    }
}
#[cfg(test)]
#[test]
fn roundtrip() {
    let mut p = [const { A::new(0) }; 1024];
    let args = [1u64, p.as_mut_ptr() as u64];
    let mut b = unsafe { payload::Bare::from_start(args.as_ptr()) };
    let mut c = Client(Pages(p.as_mut_ptr()));
    assert_eq!(b.announce("bad/name", 1), Err(3));
    b.announce("motor-control", 1).unwrap();
    assert!(c.snapshot().is_none());
    b.publish([7; 8]);
    assert_eq!(c.snapshot(), Some([7; 8]));
    p[640].store(3, SeqCst);
    assert!(c.snapshot().is_none());
    for k in [512, 513] {
        p[k].store(u64::MAX - 4, Relaxed)
    }
    for i in 0..32 {
        c.try_send(0, i).unwrap()
    }
    assert_eq!(c.try_send(0, 0), Err(2));
    for i in 0..32 {
        assert_eq!(b.try_recv(0), Some(i))
    }
    assert_eq!(b.try_recv(0), None);
}

/// Synchronous shell ABI. Only the trusted barectl ELF holds this right.
#[cfg(not(test))]
pub fn control(cpu: u64, op: u64, path: &[u8]) -> i64 {
    super::call(
        Selector::BARE_CONTROL,
        cpu,
        op,
        path.as_ptr() as u64,
        path.len() as u64,
        0,
    )
}
