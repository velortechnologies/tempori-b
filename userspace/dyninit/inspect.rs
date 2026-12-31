use super::*;
use tempori::inspect::*;
pub fn test(remote: u8) {
    let error: u64;
    unsafe {
        core::arch::asm!("svc #26",in("x8")crate::sysno::Selector::INSPECT_SYSTEM as u64,inlateout("x0")0u64=>_,inlateout("x1")0u64=>error,inlateout("x2")u64::MAX=>_);
    }
    check(error == 3, 196);
    check(
        tempori::driver::Uart1::bind().err() == Some(8)
            && tempori::driver::DmaBuffer::alloc(1).err() == Some(8),
        230,
    );
    let s = system().unwrap();
    check(
        s.uptime_ns > 0
            && s.slots == 16
            && s.role(0) == Some(Role::Boot)
            && s.role(remote as u64) == Some(Role::Shared)
            && s.role(s.cpus) == None,
        180,
    );
    if remote == 4 {
        check(
            s.role(2) == Some(Role::Isolated) && s.role(3) == Some(Role::Dedicated),
            181,
        )
    }
    for cpu in 1..s.cpus {
        if s.role(cpu) == Some(Role::Bare) {
            check(
                plan(cpu as u8, 1, Policy::Fifo).spawn(CHILD, 1) == Err(3),
                199,
            );
            write(b"inspect: bare placement rejected\n");
        }
    }
    let m = memory().unwrap();
    check(
        m.page_bytes == 4096
            && m.initial_pages > m.free_pages
            && m.ram_bytes >= m.initial_pages * 4096
            && m.shm_objects == 0,
        182,
    );
    check(
        process_at(0).unwrap().threads == 1
            && thread(0, 0).unwrap().pid == 0
            && thread_at(0, s.slots).is_err(),
        183,
    );
    let mut seen = 0;
    for r in mappings(0) {
        let r = r.unwrap();
        check(r.bytes > 0 && r.flags != 7, 184);
        match (r.kind, r.flags) {
            (Kind::ImageAndMainStack, 5) => seen |= 1,
            (Kind::Heap, 6) => seen |= 2,
            _ => (),
        }
    }
    check(seen == 3, 185);
    let mut cfg = plan(remote, 3, Policy::RoundRobin);
    cfg.held = true;
    let p = cfg.spawn(CHILD, 26).unwrap();
    let info = process(p).unwrap();
    check(
        info.held && info.cpu == remote as u64 && info.base == 3 && thread(p, p).unwrap().held,
        186,
    );
    resume(p).unwrap();
    check(recv(p, limit()) == Ok(26), 187);
    check(
        space(p).unwrap().pid == p && mappings(p).any(|x| x.unwrap().flags == 5),
        188,
    );
    // The peer is blocked waiting for our reply; wait for its owner to publish.
    let deadline = limit();
    loop {
        let q = sample(|| scheduler(remote as u64));
        if q.blocked == 1 && q.runnable == 0 {
            break;
        }
        check(now() < deadline, 225);
    }
    let paused = sample(|| thread_stats(p, p));
    check(paused.state == 0 && paused.starts > 0, 226);
    for _ in 0..32 {
        let t = sample(|| thread_stats(p, p));
        check(
            t.cpu_ticks == paused.cpu_ticks && t.ready_ticks == paused.ready_ticks,
            227,
        );
    }
    send(p, 1).unwrap();
    let end = limit();
    loop {
        match mappings(p).next() {
            Some(Ok(_)) => check(now() < end, 197),
            Some(Err(2)) => break,
            _ => exit(198),
        }
    }
    join(p, 26);
    check(
        matches!(process(p), Err(3)) && matches!(space(p), Err(3)),
        189,
    );
    write(b"inspect: system + process + VM + access OK\n");
}

fn sample<T>(mut f: impl FnMut() -> Result<T, u64>) -> T {
    for _ in 0..16 {
        match f() {
            Ok(v) => return v,
            Err(2) => continue,
            _ => exit(200),
        }
    }
    exit(201)
}
pub fn accounting(remote: u8) {
    let s = system().unwrap();
    check(
        scheduler(s.cpus) == Err(3) && irq(1, 1024) == Err(3) && irq(u64::MAX, 0) == Err(3),
        202,
    );
    check(
        ticks_to_ns(1, 0) == None
            && ticks_to_ns(u64::MAX, 1) == None
            && ticks_to_ns(62500000, 62500000) == Some(1000000000),
        203,
    );
    for cpu in 0..s.cpus {
        if s.role(cpu) == Some(Role::Bare) {
            check(scheduler(cpu) == Err(8) && irq(cpu, 1) == Err(8), 204);
            continue;
        }
        let q = sample(|| scheduler(cpu));
        check(
            q.runnable <= q.peak_runnable && q.preemptions <= q.switches,
            205,
        );
        let meta = sample(|| irq(cpu, 1023));
        check(
            meta.frequency > 0 && meta.timer_id == 30 && meta.ipi_id == 1,
            206,
        );
        let timer = sample(|| irq(cpu, meta.timer_id));
        let ipi = sample(|| irq(cpu, meta.ipi_id));
        if cpu != 0 {
            check(
                timer.count > 0 && timer.max_ticks <= timer.total_ticks && timer.max_ticks > 0,
                207,
            );
            check((ipi.count > 0) == (s.role(cpu) == Some(Role::Shared)), 208);
        }
    }
    let a = thread_stats(0, 0).unwrap();
    let before = scheduler(1).unwrap();
    let n = timer_irqs();
    let irq0 = irq(1, 30).unwrap();
    for _ in 0..64 {
        yield_cpu();
        let t = thread_stats(0, 0).unwrap();
        check(t.state == 1 && t.cpu_ticks >= a.cpu_ticks, 209);
    }
    let b = thread_stats(0, 0).unwrap();
    check(
        b.yields == a.yields + 64
            && b.starts == a.starts
            && b.preemptions == a.preemptions
            && b.cpu_ticks > a.cpu_ticks,
        210,
    );
    sleep_until(now() + 3_000_000);
    let c = thread_stats(0, 0).unwrap();
    let after = scheduler(1).unwrap();
    let irq1 = irq(1, 30).unwrap();
    check(
        c.yields == b.yields && c.starts > b.starts && c.preemptions == b.preemptions,
        211,
    );
    check(
        after.idle > before.idle
            && after.busy > before.busy
            && after.switches >= before.switches + 2,
        212,
    );
    check(
        after.busy - before.busy + after.idle - before.idle == after.sampled_at - before.sampled_at,
        213,
    );
    check(
        irq1.count > irq0.count
            && irq1.count - irq0.count == timer_irqs() - n
            && irq1.total_ticks >= irq0.total_ticks
            && irq1.max_ticks >= irq0.max_ticks,
        214,
    );
    let mut launch = plan(remote, 16, Policy::Fifo);
    launch.held = true;
    let p = launch.spawn(CHILD, 27).unwrap();
    let fresh = sample(|| thread_stats(p, p));
    check(
        fresh.starts == 0
            && fresh.yields == 0
            && fresh.boosts == 0
            && fresh.cpu_ticks == 0
            && fresh.ready_ticks == 0,
        224,
    );
    resume(p).unwrap();
    if recv(p, limit()) != Ok(27) {
        exit(wait(p, limit()).unwrap_or(215))
    }
    let old = sample(|| thread_stats(p, p));
    let first = sample(|| scheduler(remote as u64));
    let mut last = old;
    for _ in 0..256 {
        let t = sample(|| thread_stats(p, p));
        let q = sample(|| scheduler(remote as u64));
        check(
            t.cpu_ticks >= last.cpu_ticks && t.starts == 1 && t.preemptions == 0 && t.state == 1,
            216,
        );
        check(
            q.busy - first.busy + q.idle - first.idle == q.sampled_at - first.sampled_at,
            217,
        );
        last = t;
    }
    check(last.cpu_ticks > old.cpu_ticks, 218);
    signal(p, 1).unwrap();
    join(p, 27);
    check(thread_stats(p, p) == Err(3), 219);
    write(b"stats: time conservation + idle + IRQ + 256 remote reads OK\n");
}
pub fn boost(p: Pid) {
    check(sample(|| thread_stats(p, p)).boosts > 0, 220);
    write(b"stats: PI events OK\n");
}

pub fn queue(children: &[Pid]) {
    // All five on the caller's CPU, all below this supervisor. Force a
    // decision without sleeping so none can run before the snapshot.
    yield_cpu();
    let q = scheduler(1).unwrap();
    check(
        q.runnable == 6 && q.blocked == 0 && q.peak_runnable >= 6,
        228,
    );
    for &p in children {
        let t = thread_stats(p, p).unwrap();
        check(
            t.state == 2 && t.ready_ticks > 0 && t.starts == 0 && t.cpu_ticks == 0,
            229,
        );
    }
    write(b"stats: blocked freeze + six runnable OK\n");
}
