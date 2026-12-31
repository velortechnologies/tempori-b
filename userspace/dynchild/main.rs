#![no_std]
#![no_main]
mod shared;
use core::arch::asm;
use tempori::{dynamic::*, exit, process::*};
#[unsafe(no_mangle)]
unsafe extern "C" fn _start(args: *const u64) -> ! {
    let arg = unsafe { args.read_unaligned() };
    let peer = unsafe { args.add(1).read_unaligned() };
    let me = pid().unwrap();
    if me == 0 || kill(0) != Err(8) {
        exit(91)
    }
    match arg {
        27 => {
            use tempori::inspect::*;
            if scheduler(1) != Err(8)
                || irq(1, 30) != Err(8)
                || thread_stats(0, 0) != Err(8)
                || thread_stats(me, 0) != Err(3)
            {
                exit(221)
            }
            let t = thread_stats(me, me).unwrap();
            if t.starts != 1 || t.yields != 0 || t.boosts != 0 {
                exit(222)
            }
            let n = timer_irqs();
            send(0, 27).unwrap();
            while wait_signal(1, 0) != Ok(1) {
                core::hint::spin_loop()
            }
            if timer_irqs() != n {
                exit(223)
            }
            exit(27)
        }
        26 => {
            use tempori::inspect::*;
            if process(me).unwrap().pid != me
                || space(me).is_err()
                || !matches!(memory(), Err(8))
                || !matches!(process(0), Err(8))
                || !matches!(mappings(0).next(), Some(Err(8)))
            {
                exit(190)
            }
            send(0, 26).unwrap();
            recv(0, now() + 2_000_000_000).unwrap();
            exit(26)
        }
        20..=25 => shared::run(arg),
        1 => exit(1),
        2 => {
            // dispatch order and FIFO vs equal-priority peers
            send(0, now()).unwrap();
            exit(2)
        }
        3 => {
            // The peer can start late on a loaded host. Run until it takes the core.
            let end = now() + 1_000_000_000;
            loop {
                let got: u64;
                let tls: u64;
                let hi: u64;
                // No SVC or yield between writes and reads.
                unsafe {
                    asm!(".arch_extension simd","msr tpidr_el0,{tag}","fmov d0,{tag}","fmov d31,{tag}",
                    "mov x10,#0x80","lsl x10,x10,#16","2:","subs x10,x10,#1","b.ne 2b",
                    "fmov {got},d0","fmov {hi},d31","mrs {tls},tpidr_el0",
                    tag=in(reg)me,got=out(reg)got,hi=out(reg)hi,tls=out(reg)tls,out("x10") _,options(nostack))
                }
                if (got, hi, tls) != (me, me, me) {
                    exit(93)
                }
                let t = tempori::inspect::thread_stats(me, me).unwrap();
                if preemptions() > 0 && t.preemptions > 0 && t.starts >= 2 && t.ready_ticks > 0 {
                    exit(3)
                }
                if now() >= end {
                    exit(94)
                }
            }
        }
        4 => {
            send(0, 1).unwrap();
            loop {
                core::hint::spin_loop()
            }
        }
        5 => {
            // Once boosted by the supervisor this can bypass a CPU hog.
            let p = priority();
            send(0, p).unwrap();
            wait_signal(1, u64::MAX).unwrap();
            exit(priority())
        }
        6 => {
            let peer = recv(0, now() + 1_000_000_000).unwrap();
            let v = recv(peer, now() + 1_000_000_000).unwrap();
            exit(v)
        }
        7 => {
            send(peer, 77).unwrap();
            exit(7)
        }
        8 => {
            wait_signal(1, u64::MAX).unwrap();
            exit(8)
        }
        10 => {
            let ticks = timer_irqs();
            let end = now() + 8_000_000;
            while now() < end {
                core::hint::spin_loop()
            }
            if ticks != timer_irqs() {
                exit(96)
            }
            exit(10)
        }
        11 => {
            let old = recv(0, now() + 1_000_000_000).unwrap();
            if wait(old, 0) != Err(8) || kill(old).is_err() {
                exit(97)
            }
            let next = recv(0, now() + 1_000_000_000).unwrap();
            if kill(old) != Err(3) || kill(next) != Err(8) {
                exit(98)
            }
            exit(11)
        }
        12 => {
            if recv(0, now() + 1_000_000_000) != Ok(12) || recv(0, now() + 1_000_000_000) != Ok(34)
            {
                exit(99)
            }
            exit(12)
        }
        13 | 14 => {
            use tempori::thread::{self, Builder};
            let cpu = recv(0, now() + 2_000_000_000).unwrap() as u8;
            let cfg = Builder::new().cpu(cpu).priority(3);
            if cfg.priority(31).spawn(|| {}).err() != Some(8) {
                exit(101)
            }
            let h = cfg.spawn(move || {
                if thread::cpu() != Ok(cpu) || pid() != Ok(me) || kill(0) != Err(8) {
                    exit(102)
                }
                send(me, 77).unwrap();
                29u32
            });
            if arg == 13 {
                exit(if h.err() == Some(8) { 13 } else { 103 })
            }
            let h = h.unwrap();
            if recv(h.id(), now() + 2_000_000_000) != Ok(77) || h.join() != Ok(29) {
                exit(104)
            }
            exit(14)
        }
        9 => unsafe { asm!("brk #1", options(noreturn)) },
        _ => exit(95),
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(92)
}
