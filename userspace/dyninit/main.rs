#![no_std]
#![no_main]
mod inspect;
#[cfg(bpoll_bench)]
mod pollbench;
mod shared;
#[path = "../../abi/syscalls.rs"]
mod sysno;
mod threads;
use tempori::{dynamic::*, exit, process::*, write};
const CHILD: &[u8] = b"/sbin/dynchild";
fn check(ok: bool, n: u64) {
    if !ok {
        exit(n)
    }
}
fn limit() -> u64 {
    now() + 2_000_000_000
}
fn join(p: Pid, v: u64) {
    check(wait(p, limit()) == Ok(v), 25)
}
fn plan(cpu: u8, priority: u8, policy: Policy) -> Launch {
    Launch {
        cpu,
        priority,
        policy,
        held: false,
        peer: None,
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn _start() -> ! {
    #[cfg(bpoll_bench)]
    pollbench::run();
    let remote = match plan(2, 1, Policy::Fifo).spawn(CHILD, 1) {
        Ok(probe) => {
            join(probe, 1);
            2
        }
        Err(3) => {
            check(plan(3, 1, Policy::Fifo).spawn(CHILD, 1) == Err(3), 30);
            write(b"dyn: reserved CPUs rejected\n");
            4
        }
        _ => exit(31),
    };
    inspect::test(remote);
    inspect::accounting(remote);
    threads::test(remote);
    threads::more(remote);
    shared::test(remote);
    check(plan(0, 1, Policy::Fifo).spawn(CHILD, 1) == Err(3), 32);
    join(plan(remote, 1, Policy::Fifo).spawn(CHILD, 10).unwrap(), 10);
    write(b"dyn: FIFO tickless OK\n");
    let mut ids = [0; 15];
    let mut cfg = plan(remote, 4, Policy::RoundRobin);
    cfg.held = true;
    for round in 0..4 {
        for (n, id) in ids.iter_mut().enumerate() {
            cfg.cpu = if (n + round) % 2 == 0 { 1 } else { remote };
            let old = *id;
            *id = cfg.spawn(CHILD, 1).unwrap();
            if round > 0 {
                check(
                    tempori::inspect::thread_stats(old, old) == Err(3)
                        && matches!(tempori::inspect::process(old), Err(3))
                        && kill(old) == Err(3)
                        && send(old, 0) == Err(3)
                        && wait(old, 0) == Err(3),
                    20,
                )
            }
        }
        check(cfg.spawn(CHILD, 1) == Err(2), 21);
        for id in ids {
            resume(id).unwrap();
        }
        for id in ids {
            join(id, 1)
        }
    }
    write(b"dyn: 16 live, stale PID + 60 reaps OK\n");
    // All workers on CPU1 remain below this manager until it sleeps.
    let mut p = [0; 5];
    for (i, (level, policy)) in [
        (2, Policy::Fifo),
        (2, Policy::Fifo),
        (4, Policy::Edf(300_000_000)),
        (4, Policy::Edf(100_000_000)),
        (6, Policy::Fifo),
    ]
    .into_iter()
    .enumerate()
    {
        p[i] = plan(1, level, policy).spawn(CHILD, 2).unwrap()
    }
    inspect::queue(&p);
    sleep_until(now() + 20_000_000);
    let mut last = 0;
    for k in [4, 3, 2, 0, 1] {
        let at = recv(p[k], limit()).unwrap();
        check(at > last, 22);
        last = at;
        join(p[k], 2)
    }
    write(b"dyn: FIFO + EDF order OK\n");
    let rr = plan(1, 4, Policy::RoundRobin);
    for kind in [14, 13] {
        let p = Launch { held: true, ..rr }.spawn(CHILD, kind).unwrap();
        if kind == 14 {
            tempori::thread::grant_cpu(p, remote).unwrap();
        }
        send(p, remote as u64).unwrap();
        resume(p).unwrap();
        join(p, kind);
    }
    write(b"threads: child CPU grant + reuse OK\n");
    let a = rr.spawn(CHILD, 3).unwrap();
    let b = rr.spawn(CHILD, 3).unwrap();
    join(a, 3);
    join(b, 3);
    write(b"dyn: RR preemption + SIMD/TLS OK\n");
    let mid = plan(remote, 8, Policy::Fifo).spawn(CHILD, 4).unwrap();
    check(recv(mid, limit()) == Ok(1), 26);
    let low = plan(remote, 1, Policy::Fifo).spawn(CHILD, 5).unwrap();
    check(recv(low, limit()) == Ok(16), 27);
    inspect::boost(low);
    kill(mid).unwrap();
    join(mid, KILLED);
    signal(low, 1).unwrap();
    join(low, 1);
    write(b"dyn: inter-CPU PI + rollback OK\n");
    let target = Launch { held: true, ..rr }.spawn(CHILD, 6).unwrap();
    let mut sender = plan(remote, 7, Policy::RoundRobin);
    sender.peer = Some(target);
    let src = sender.spawn(CHILD, 7).unwrap();
    send(target, src).unwrap();
    resume(target).unwrap();
    join(target, 77);
    join(src, 7);
    let full = Launch { held: true, ..rr }.spawn(CHILD, 12).unwrap();
    send(full, 12).unwrap();
    check(
        send(full, 99) == Err(2) && send_until(full, 99, now() + 1_000_000) == Err(6),
        33,
    );
    resume(full).unwrap();
    send_until(full, 34, limit()).unwrap();
    join(full, 12);
    write(b"dyn: blocking send + timeout OK\n");
    let blocked = rr.spawn(CHILD, 8).unwrap();
    check(recv(blocked, now() + 2_000_000) == Err(6), 28);
    kill(blocked).unwrap();
    join(blocked, KILLED);
    join(rr.spawn(CHILD, 9).unwrap(), FAULT);
    write(b"dyn: channels + fault cleanup OK\n");
    let victim = rr.spawn(CHILD, 8).unwrap();
    let holder = Launch { held: true, ..rr }.spawn(CHILD, 11).unwrap();
    grant_kill(holder, Some(victim)).unwrap();
    send(holder, victim).unwrap();
    resume(holder).unwrap();
    join(victim, KILLED);
    let next = rr.spawn(CHILD, 8).unwrap();
    send(holder, next).unwrap();
    join(holder, 11);
    signal(next, 1).unwrap();
    join(next, 8);
    write(b"dyn: scoped kill + PID reuse OK\n");
    // Root exit must clean up a parked child and a CPU-bound one.
    rr.spawn(CHILD, 8).unwrap();
    plan(remote, 5, Policy::Fifo).spawn(CHILD, 4).unwrap();
    threads::drain(remote);
    exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(90)
}
