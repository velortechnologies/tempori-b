use super::*;
use core::sync::atomic::{AtomicU64, Ordering::*};
use tempori::shm::{Access::*, Handle, create};
fn token() -> u64 {
    recv(0, now() + 2_000_000_000).unwrap()
}
pub fn run(mode: u64) -> ! {
    if mode == 25 {
        let o = create(1).unwrap();
        let p = o.map(ReadWrite).unwrap();
        unsafe {
            p.cast::<u64>().write_volatile(25);
        }
        send(0, o.grant(0, Read).unwrap().token()).unwrap();
        wait_signal(1, u64::MAX).unwrap();
        exit(170)
    }
    if mode == 21 {
        if Handle::from_token(token()) != Err(8) {
            exit(171)
        }
        send(0, 21).unwrap();
    }
    let h = Handle::from_token(token()).unwrap();
    if h.pages() != Ok(2) || h.grant(0, Read) != Err(8) {
        exit(172)
    }
    if mode == 21 && h.map(ReadWrite) != Err(8) {
        exit(173)
    }
    let base = h.map(if mode == 21 { Read } else { ReadWrite }).unwrap();
    if mode == 20 {
        send(0, 20).unwrap();
        let end = now() + 2_000_000_000;
        unsafe {
            let seq = AtomicU64::from_ptr(base.cast());
            let reply = AtomicU64::from_ptr(base.add(8184).cast());
            for k in 1..=1024u64 {
                while seq.load(Acquire) != k {
                    if now() >= end {
                        exit(174)
                    }
                }
                reply.store(k * 7, Release);
            }
        }
        exit(20)
    }
    if unsafe { base.cast::<u64>().read_volatile() } != 1024 {
        exit(175)
    }
    if mode != 21 {
        send(0, mode).unwrap();
    }
    match mode {
        21 => unsafe { asm!("str xzr,[{}]",in(reg)base) },
        22 => {
            token();
            if h.pages() != Err(8) {
                exit(176)
            }
            unsafe { asm!("ldr xzr,[{}]",in(reg)base) }
        }
        23 => {
            h.unmap().unwrap();
            unsafe { asm!("ldr xzr,[{}]",in(reg)base) }
        }
        24 => unsafe {
            // A valid RET must still fault on the NX mapping.
            base.cast::<u32>().write_volatile(0xd65f03c0);
            asm!("dsb ish","isb","blr {0}",in(reg)base,out("x30") _)
        },
        _ => (),
    }
    exit(177)
}
