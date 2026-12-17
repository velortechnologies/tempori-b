use super::*;
use core::sync::atomic::{AtomicU64, Ordering::*};
use tempori::shm::{Access::*, Handle, create};
pub fn test(remote: u8) {
    let cfg = plan(remote, 7, Policy::RoundRobin);
    check(create(0) == Err(3) && create(513) == Err(3), 150);
    let obj = create(2).unwrap();
    let base = obj.map(ReadWrite).unwrap();
    use tempori::inspect as view;
    let shared = || {
        view::mappings(0)
            .map(Result::unwrap)
            .find(|r| r.kind == view::Kind::Shared)
    };
    check(
        shared().is_some_and(|r| r.flags == 6 && r.base == base as u64 && r.bytes == 8192)
            && view::memory().unwrap().shm_pages == 2
            && view::space(0).unwrap().shared_pages == 2,
        193,
    );
    check(obj.map(Read) == Err(2), 151);
    let peer = cfg.spawn(CHILD, 20).unwrap();
    let grant = obj.grant(peer, ReadWrite).unwrap();
    check(
        grant.pages() == Err(8) && obj.grant(peer, Read) == Err(2),
        152,
    );
    send(peer, grant.token()).unwrap();
    // Only the grant and ready marker travel by IPC. The data and sequence
    // counters travel directly between EL0 address spaces.
    check(recv(peer, limit()) == Ok(20), 153);
    let end = limit();
    unsafe {
        let seq = AtomicU64::from_ptr(base.cast());
        let reply = AtomicU64::from_ptr(base.add(8184).cast());
        for k in 1..=1024u64 {
            seq.store(k, Release);
            while reply.load(Acquire) != k * 7 {
                check(now() < end, 154)
            }
        }
    }
    join(peer, 20);
    obj.unmap().unwrap();
    check(
        shared().is_none() && view::space(0).unwrap().grants == 1,
        194,
    );
    let p = obj.map(Read).unwrap();
    check(shared().unwrap().flags == 4, 195);
    check(
        unsafe { p.add(8184).cast::<u64>().read_volatile() } == 7168,
        155,
    );
    obj.unmap().unwrap();
    write(b"shm: 1024 shared rounds + remap OK\n");
    let new = cfg.spawn(CHILD, 21).unwrap();
    send(new, grant.token()).unwrap();
    check(recv(new, limit()) == Ok(21), 156);
    let ro = obj.grant(new, Read).unwrap();
    send(new, ro.token()).unwrap();
    join(new, FAULT);
    for mode in 22..=24 {
        let j = cfg.spawn(CHILD, mode).unwrap();
        let h = obj.grant(j, ReadWrite).unwrap();
        send(j, h.token()).unwrap();
        check(recv(j, limit()) == Ok(mode), 157);
        if mode == 22 {
            obj.revoke(j).unwrap();
            check(obj.revoke(j) == Err(3), 158);
            send(j, 1).unwrap();
        }
        join(j, FAULT);
    }
    obj.close().unwrap();
    let fresh = create(2).unwrap();
    check(fresh != obj && obj.pages() == Err(8), 159);
    let p = fresh.map(Read).unwrap();
    check(
        unsafe {
            p.cast::<u64>().read_volatile() == 0 && p.add(8184).cast::<u64>().read_volatile() == 0
        },
        160,
    );
    fresh.close().unwrap();
    write(b"shm: RO + revoke + unmap + NX + stale grant OK\n");
    let owner = cfg.spawn(CHILD, 25).unwrap();
    let h = Handle::from_token(recv(owner, limit()).unwrap()).unwrap();
    let p = h.map(Read).unwrap();
    check(unsafe { p.cast::<u64>().read_volatile() } == 25, 161);
    kill(owner).unwrap();
    join(owner, KILLED);
    check(h.pages() == Err(8), 162);
    let big = create(512).unwrap();
    let last = big.map(ReadWrite).unwrap();
    unsafe {
        last.add((2 << 20) - 1).write_volatile(19);
        check(last.add((2 << 20) - 1).read_volatile() == 19, 164);
    }
    big.close().unwrap();
    let slots: [Handle; 16] = core::array::from_fn(|_| create(1).unwrap());
    check(create(1) == Err(2), 163);
    for h in slots {
        h.close().unwrap();
    }
    write(b"shm: owner kill + capacity OK\n");
}
