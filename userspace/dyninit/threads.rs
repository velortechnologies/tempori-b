use super::*;
use core::sync::atomic::{AtomicU64, Ordering::*};
use tempori::thread::{self, Builder, Mutex};
static COUNT: Mutex<u64> = Mutex::new(0);
static START: AtomicU64 = AtomicU64::new(0);
pub fn test(remote: u8) {
    let cfg = Builder::new().cpu(remote).priority(12).stack_size(32768);
    check(thread::current() == Ok(0), 100);
    check(cfg.stack_size(262145).spawn(|| {}).is_err(), 101);
    let first = cfg
        .suspended()
        .spawn(move || {
            check(pid() == Ok(0) && thread::current().unwrap() != 0, 102);
            check(wait_signal(1, limit()) == Ok(1), 103);
            START.store(1, Release);
            thread::futex_wake(&START, 1).unwrap();
            42u32
        })
        .unwrap();
    let tid = first.id();
    use tempori::inspect as view;
    check(
        view::thread(0, tid).unwrap().held
            && view::process(0).unwrap().threads == 2
            && view::mappings(0).any(|r| r.unwrap().kind == view::Kind::WorkerStack),
        191,
    );
    check(wait(tid, now()) == Err(3) && kill(tid) == Err(3), 142);
    check(first.join_until(now()) == Err(6), 104);
    signal(tid, 1).unwrap();
    first.resume().unwrap();
    if START.load(Acquire) == 0 {
        check(
            matches!(thread::futex_wait(&START, 0, limit()), Ok(()) | Err(2)),
            105,
        );
    }
    check(first.join_until(limit()) == Ok(42), 106);
    check(matches!(view::thread(0, tid), Err(3)), 192);
    write(b"threads: join + futex OK\n");
    let worker = cfg
        .spawn(|| {
            while !thread::cancelled() {
                let _ = wait_signal(2, u64::MAX);
            }
            17u32
        })
        .unwrap();
    check(signal(tid, 1).is_err(), 107);
    worker.cancel().unwrap();
    check(worker.join_until(limit()) == Ok(17), 108);
    write(b"threads: cancel + stale TID OK\n");
    for wave in 0..4 {
        let mut jobs: [Option<thread::JoinHandle>; 8] = core::array::from_fn(|_| None);
        for (i, h) in jobs.iter_mut().enumerate() {
            *h = Some(
                cfg.cpu(if i % 2 == 0 { 1 } else { remote })
                    .suspended()
                    .spawn(move || {
                        let p = tempori::heap::allocate(64, 8);
                        check(!p.is_null(), 109);
                        unsafe {
                            p.write(i as u8);
                        }
                        for _ in 0..64 {
                            let mut n = COUNT.lock().unwrap_or_else(|e| exit(120 + e));
                            *n += 1;
                        }
                        unsafe { check(p.read() == i as u8 && tempori::heap::release(p), 110) }
                        (wave * 8 + i) as u32
                    })
                    .unwrap(),
            );
        }
        for h in jobs.iter().flatten() {
            h.resume().unwrap();
        }
        for (i, h) in jobs.into_iter().flatten().enumerate() {
            match h.join_until(limit()) {
                Ok(v) if v == (wave * 8 + i) as u64 => (),
                Ok(v) => exit(1000 + v + (v >> 32)),
                Err(e) => exit(2000 + e),
            }
        }
    }
    check(*COUNT.lock().unwrap_or_else(|e| exit(120 + e)) == 2048, 112);
    write(b"threads: shared heap + mutex OK\n");
}
static PI: Mutex<u64> = Mutex::new(0);
pub fn more(remote: u8) {
    let cfg = Builder::new().cpu(remote).priority(3).stack_size(16384);
    let rr = cfg.priority(10).suspended();
    let tls = || -> u32 {
        let id = thread::current().unwrap();
        unsafe {
            core::arch::asm!("msr tpidr_el0,{}",in(reg)id);
        }
        for _ in 0..50 {
            yield_cpu();
            let saved: u64;
            unsafe {
                core::arch::asm!("mrs {},tpidr_el0",out(reg)saved);
            }
            check(saved == id, 145);
        }
        27
    };
    let a = rr.spawn(tls).unwrap();
    let b = rr.spawn(tls).unwrap();
    a.resume().unwrap();
    b.resume().unwrap();
    check(a.join() == Ok(27) && b.join() == Ok(27), 146);
    write(b"threads: TLS registers OK\n");
    let low = cfg
        .spawn(|| {
            let mut g = PI.lock().unwrap();
            signal(0, 8).unwrap();
            let end = limit();
            while priority() != 16 {
                check(now() < end, 131)
            }
            *g = 55;
            drop(g);
            while priority() != 3 {
                check(now() < end, 132)
            }
            88u32
        })
        .unwrap();
    check(wait_signal(8, limit()) == Ok(8), 133);
    check(*PI.lock_until(limit()).unwrap() == 55, 134);
    check(low.join_until(limit()) == Ok(88), 135);
    write(b"threads: PI boost + restore OK\n");
    let fault=cfg.spawn(||{
        unsafe{core::arch::asm!("mov x9,sp","lsr x9,x9,#21","add x9,x9,#1","lsl x9,x9,#21","sub x9,x9,#4,lsl #12","stur xzr,[x9,#-8]",out("x9") _);}
        99u32
    }).unwrap();
    check(fault.join_until(limit()) == Ok(FAULT), 136);
    for _ in 0..24 {
        let h = cfg
            .spawn(|| {
                signal(0, 16).unwrap();
            })
            .unwrap();
        h.detach().unwrap();
        check(wait_signal(16, limit()) == Ok(16), 137);
    }
    write(b"threads: guard + detach OK\n");
}
pub fn drain(remote: u8) {
    let cfg = Builder::new().cpu(remote).priority(10);
    cfg.spawn(|| -> () {
        signal(0, 32).unwrap();
        loop {
            core::hint::spin_loop()
        }
    })
    .unwrap()
    .detach()
    .unwrap();
    check(wait_signal(32, limit()) == Ok(32), 138);
    cfg.cpu(1)
        .suspended()
        .spawn(|| -> () { exit(139) })
        .unwrap()
        .detach()
        .unwrap();
    write(b"threads: drain running + held\n");
}
