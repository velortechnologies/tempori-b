//! Threads share the leader's address space. The leader alone spawns,
//! joins and detaches. Only reclaim (after switching stacks) publishes DONE.
use super::*;
use kernel::bsp::aspace;
static MEMBERS: [A; N] = [const { A::new(0) }; N];
pub(super) fn group(i: usize) -> usize {
    DIR[i].leader.load(Acquire) as usize
}
pub(super) fn leader(i: usize) -> bool {
    group(i) == i
}
fn root(i: usize) -> u64 {
    unsafe { (*tcb(i)).root & 0xffff_ffff }
}
pub(super) fn spawn(i: usize, entry: u64, arg: u64, config: u64, pages: u64) -> Result<u64, u64> {
    let _guard = transaction();
    let cpu = config as u8 as usize;
    let pri = (config >> 8) as u8;
    let policy = (config >> 16) as u8;
    let ns = config >> 32;
    if !leader(i)
        || stopping(i)
        || (i != 0
            && (cpu >= MAX_CPUS
                || DIR[i].cpus.load(Acquire) & (1 << cpu) == 0
                || pri as u64 > DIR[i].base.load(Acquire)
                || policy != RR))
    {
        return Err(8);
    }
    if !(1..MAX_CPUS).contains(&cpu)
        || REPORTS[cpu].role.load(Acquire) != 1
        || pri > 31
        || policy > EDF
        || config & 0xfe000000 != 0
        || (policy == EDF) != (ns != 0)
        || !(1..=64).contains(&pages)
        || entry & 3 != 0
    {
        return Err(3);
    }
    let due = if policy == EDF {
        time::monotonic_ns().checked_add(ns).ok_or(3u64)?
    } else {
        NONE
    };
    let pte = unsafe { aspace::job_leaf(root(i), entry) }.ok_or(3u64)?;
    if pte & (1 << 54) != 0 || pte & 128 == 0 {
        return Err(3);
    }
    let k = free_slot()?;
    let id = next_id(k)?;
    let pa = ram::take(3).ok_or(12u64)?;
    let pages = pages as usize;
    let Some(run) = ram::take(1 + pages) else {
        unsafe { ram::give(pa, 3) };
        return Err(12);
    };
    unsafe {
        ptr::write_bytes(run as *mut u8, 0, (1 + pages) * 4096);
        let user_sp = aspace::thread_stack(root(i), k, pages, Some(run));
        ((run + (1 + pages) * 4096 - 16) as *mut u64).write(arg);
        ptr::write_bytes(pa as *mut u8, 0, 12288);
        let sp = sched::new_frame(pa + 4096, 8192, worker);
        (pa as *mut Tcb).write(Tcb {
            sp,
            root: (*tcb(i)).root,
            fp: Fp::zero(),
            policy,
            preemptions: 0,
            due,
            until: NONE,
            block: Block::No,
            image: &[],
            arg: entry,
            user_sp,
            run,
            pages,
        });
    }
    MEMBERS[i].fetch_or(1 << k, Release);
    publish(k, i, id, pa, cpu, pri, NONE, config & (1 << 24) != 0)
}
pub(super) fn finish(i: usize, tagged: u64) {
    let _guard = transaction();
    unsafe {
        let t = &*tcb(i);
        let p = group(i);
        let base = tagged & 0xffff_ffff;
        aspace::thread_stack(base, i, t.pages, None);
        let tag = ((p + 1) as u64) << 48;
        asm!("dsb ishst","tlbi aside1is, {}","dsb ish","isb",in(reg)tag);
        ram::give(t.run, 1 + t.pages);
    }
}
pub(super) fn reap(j: usize) -> u64 {
    let r = &DIR[j];
    let code = r.result.load(Acquire);
    for k in 0..N {
        let _ = BOXES[j][k].recv();
        let _ = BOXES[k][j].recv();
    }
    MEMBERS[group(j)].fetch_and(!(1 << j), Release);
    r.state.store(EMPTY, Release);
    code
}
pub(super) fn complete(j: usize) {
    let _guard = transaction();
    let r = &DIR[j];
    r.state.store(DONE, Release);
    if r.detached.load(Acquire) != 0 {
        reap(j);
    }
}
pub(super) fn drained(i: usize) -> bool {
    MEMBERS[i].load(Acquire) == 0
}
pub(crate) fn drain(i: usize) {
    if drained(i) {
        return;
    }
    {
        let _guard = transaction();
        for j in 1..N {
            if MEMBERS[i].load(Acquire) & (1 << j) == 0 {
                continue;
            }
            let r = &DIR[j];
            if r.state.load(Acquire) == DONE {
                reap(j);
            } else {
                r.detached.store(1, Release);
                r.stop.store(1, Release);
                poke(j);
            }
        }
    }
    while !drained(i) {
        park(Block::Drain, NONE)
    }
}
#[deny(unreachable_patterns)]
pub(super) fn manage(i: usize, op: u64, id: u64, until: u64) -> Result<u64, u64> {
    let j = index(id);
    {
        let _guard = transaction();
        let r = &DIR[j];
        if i == j
            || group(j) != i
            || r.pid.load(Acquire) != id
            || r.state.load(Acquire) == EMPTY
            || r.detached.load(Acquire) != 0
        {
            return Err(3);
        }
        match op {
            super::sysno::THREAD_DETACH => {
                if r.state.load(Acquire) == DONE {
                    reap(j);
                } else {
                    r.detached.store(1, Release);
                }
                return Ok(0);
            }
            super::sysno::THREAD_CANCEL | super::sysno::THREAD_RESUME if live(id) => {
                if op == super::sysno::THREAD_CANCEL {
                    r.cancel.store(1, Release);
                    r.held.store(0, Release)
                } else {
                    r.held.store(0, Release)
                }
                poke(j);
                return Ok(0);
            }
            super::sysno::THREAD_JOIN => (),
            _ => return Err(3),
        }
    }
    wait(i, Block::Join(j), until)?;
    let _guard = transaction();
    Ok(reap(j))
}

// Compare and enroll under the same lock as wake. Keys are virtual
// addresses scoped to a live group, not globally visible physical frames.
pub(super) fn futex(
    i: usize,
    key: u64,
    expected: u64,
    until: u64,
    donate: bool,
) -> Result<u64, u64> {
    let me = &DIR[i];
    {
        let _guard = transaction();
        if key & 7 != 0 {
            return Err(3);
        }
        let leaf = unsafe { aspace::job_leaf(root(i), key) }.ok_or(3u64)?;
        if leaf & 128 != 0 {
            return Err(3);
        }
        let pa = (leaf & 0xffff_f000) | (key & 4095);
        if unsafe { A::from_ptr(pa as *mut u64) }.load(Acquire) != expected {
            return Err(2);
        }
        if donate {
            let owner = expected.checked_sub(1).ok_or(3u64)?;
            if !live(owner) || group(index(owner)) != group(i) {
                return Err(4);
            }
            link(i, owner, 2)?;
        }
        me.key.store(key, Release);
    }
    peers();
    let result = wait(i, Block::Futex, until);
    let _guard = transaction();
    let pending = me.key.swap(0, AcqRel) != 0;
    me.wait.store(NONE, Release);
    peers();
    if pending {
        result?;
    }
    if pending && donate && !live(expected - 1) {
        return Err(4);
    }
    Ok(0)
}
pub(super) fn wake(i: usize, key: u64, n: u64) -> Result<u64, u64> {
    if key == 0 || key & 7 != 0 {
        return Err(3);
    }
    let _guard = transaction();
    let mut count = 0;
    for (j, r) in DIR.iter().enumerate() {
        if count < n && group(j) == group(i) && r.key.load(Acquire) == key {
            r.wait.store(NONE, Release);
            r.key.store(0, Release);
            poke(j);
            count += 1;
        }
    }
    if count > 0 {
        peers();
    }
    Ok(count)
}
