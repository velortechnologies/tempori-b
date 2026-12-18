#![no_std]
#![no_main]
#[path = "../../abi/syscalls.rs"]
mod sysno;
use core::arch::asm;
use sysno::Selector;
fn svc(op: Selector, mut x: u64, mut peer: u64, len: u64, deadline: u64) -> (u64, u64) {
    unsafe {
        asm!("svc #26",in("x8") op as u64,inlateout("x0")x,inlateout("x1")peer,inlateout("x2")len=>_,in("x3")deadline);
    }
    (x, peer)
}
fn call(op: Selector, x: u64, peer: u64) -> (u64, u64) {
    svc(op, x, peer, 0, 0)
}
fn now() -> u64 {
    call(Selector::CLOCK_NS, 0, 0).0
}
fn exit(c: u64) -> ! {
    call(Selector::EXIT, c, 0);
    loop {
        core::hint::spin_loop()
    }
}
fn check(ok: bool, c: u64) {
    if !ok {
        exit(c)
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn _start(args: *const u8) -> ! {
    let mode = unsafe { *args.add(2) };
    let me = call(Selector::TASK_ID, 0, 0).0;
    let peer = me ^ 1;
    let end = now() + 2_000_000_000;
    match (mode, me) {
        (7, 0) => {
            check(call(Selector::TASK_CANCEL, 0, 1).1 == 8, 1);
            check(call(Selector::TASK_JOIN_UNTIL, now(), 1).1 == 6, 24);
            check(
                svc(Selector::TASK_RECV_BYTES_UNTIL, 0, 1, 8, now()).1 == 6,
                25,
            );
            for _ in 0..32 {
                let d = now() + 200_000;
                check(
                    svc(Selector::TASK_RECV_WORD_UNTIL, 0, 1, 0, d).1 == 6 && now() >= d,
                    2,
                );
            }
            check(call(Selector::TASK_SEND_WORD, 42, 1).1 == 0, 3);
            check(svc(Selector::TASK_RECV_WORD_UNTIL, 0, 1, 0, end).1 == 7, 4);
            let mut out = [0u8; 8];
            check(
                svc(
                    Selector::TASK_RECV_BYTES_UNTIL,
                    out.as_mut_ptr() as u64,
                    1,
                    8,
                    end,
                ) == (8, 0)
                    && u64::from_le_bytes(out) == 99,
                5,
            );
            check(
                call(Selector::TASK_JOIN_UNTIL, end, 1) == (2, 0)
                    && call(Selector::TASK_STARTED, 0, 1) == (2, 0),
                6,
            );
            check(call(Selector::TASK_SEND_WORD, 1, 1).1 == 4, 7);
        }
        (7, 1) => {
            check(call(Selector::TASK_STARTED, 0, 0).1 == 8, 8);
            loop {
                let r = call(Selector::TASK_TRY_RECV_WORD, 0, 0);
                if r == (42, 0) {
                    break;
                }
                check(r.1 == 1 && now() < end, 9)
            }
            loop {
                let s = call(Selector::TASK_CANCEL, 0, 0).1;
                if s == 0 {
                    break;
                }
                check(s == 10 && now() < end, 10)
            }
            check(call(Selector::TASK_SEND_WORD, 99, 0).1 == 0, 11);
        }
        (8, 0) => {
            while call(Selector::TASK_STARTED, 0, 2).0 != 1 {
                check(now() < end, 22)
            }
            check(
                call(Selector::TASK_SEND_WORD, 17, 1).1 == 8
                    && call(Selector::TASK_SEND_BYTES, 0, 1).1 == 8,
                12,
            );
            check(
                svc(Selector::TASK_RECV_WORD_UNTIL, 0, 1, 0, end) == (123, 0),
                13,
            );
            check(call(Selector::TASK_JOIN_UNTIL, end, 1) == (2, 0), 23);
        }
        (8, 1) => {
            while call(Selector::TASK_PRIORITY, 0, 0).0 != 9 {
                check(now() < end, 14)
            }
            check(call(Selector::TASK_SEND_WORD, 123, 0).1 == 0, 15);
        }
        (8, 2) => {
            check(call(Selector::TASK_PRIORITY, 0, 0).0 == 5, 16);
            while call(Selector::TASK_STARTED, 0, 1).0 < 2 {
                check(now() < end, 17)
            }
        }
        (10, 0) => {
            while call(Selector::TASK_STARTED, 0, 2).0 != 1
                || call(Selector::TASK_STARTED, 0, 3).0 != 1
            {
                check(now() < end, 26)
            }
            let (mut lo, mut hi, mut sum) = (u64::MAX, 0, 0);
            for seq in 0..512 {
                let start = now();
                check(call(Selector::TASK_SEND_WORD, seq, 1).1 == 0, 27);
                check(
                    svc(
                        Selector::TASK_RECV_WORD_UNTIL,
                        0,
                        1,
                        0,
                        start + 1_000_000_000,
                    ) == (seq, 0),
                    28,
                );
                let dt = now() - start;
                lo = lo.min(dt);
                hi = hi.max(dt);
                sum += dt;
            }
            let mut line = *b"RTT ns min/mean/max 0000000000 0000000000 0000000000\n";
            for (i, mut v) in [lo, sum / 512, hi].into_iter().enumerate() {
                for k in (0..10).rev() {
                    line[20 + i * 11 + k] += (v % 10) as u8;
                    v /= 10;
                }
            }
            call(Selector::WRITE, line.as_ptr() as u64, line.len() as u64);
        }
        (10, 1) => {
            for seq in 0..512 {
                check(
                    svc(
                        Selector::TASK_RECV_WORD_UNTIL,
                        0,
                        0,
                        0,
                        now() + 1_000_000_000,
                    ) == (seq, 0),
                    29,
                );
                check(call(Selector::TASK_SEND_WORD, seq, 0).1 == 0, 30);
            }
        }
        (10, _) => {
            while call(Selector::TASK_STARTED, 0, me - 2).0 < 2 {
                for _ in 0..512 {
                    core::hint::spin_loop()
                }
            }
        }
        (9, _) => {
            let (v, s) = svc(Selector::TASK_RECV_WORD_UNTIL, 0, peer, 0, end);
            if s == 9 {
                check(call(Selector::TASK_SEND_WORD, 73, peer).1 == 0, 18)
            } else {
                check((v, s) == (73, 0), 19)
            }
        }
        _ => exit(20),
    }
    exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(21)
}
