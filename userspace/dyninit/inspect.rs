use super::*;
use tempori::inspect::*;
pub fn test(remote: u8) {
    let error: u64;
    unsafe {
        core::arch::asm!("svc #26",in("x8")90u64,inlateout("x0")0u64=>_,inlateout("x1")0u64=>error,inlateout("x2")u64::MAX=>_);
    }
    check(error == 3, 196);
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
