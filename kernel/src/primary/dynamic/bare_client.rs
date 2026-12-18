//! At most one held leader per bare CPU; all mutations under transaction().
use super::*;
use kernel::bsp::aspace;
static OWNER: [A; MAX_CPUS] = [const { A::new(NONE) }; MAX_CPUS];
static ROOT: [A; MAX_CPUS] = [const { A::new(0) }; MAX_CPUS];
static L3: [A; MAX_CPUS] = [const { A::new(0) }; MAX_CPUS];
pub(super) fn cleanup(i: usize, _lock: &mut Guard) {
    let pid = DIR[i].pid.load(Acquire);
    for cpu in 1..MAX_CPUS {
        if OWNER[cpu].load(Relaxed) != pid {
            continue;
        }
        let l3 = L3[cpu].swap(0, Relaxed);
        if l3 != 0 {
            unsafe {
                aspace::bare_unlink(ROOT[cpu].swap(0, Relaxed), i + 1);
                ram::give(l3 as usize, 1)
            }
        }
        OWNER[cpu].store(NONE, Release);
    }
}
pub(super) fn call(i: usize, op: u64, cpu: u64, pid: u64) -> Result<u64, u64> {
    let cpu = cpu as usize;
    let pa = crate::secondary::base(cpu).ok_or(3u64)?;
    let _lock = transaction();
    let owner = &OWNER[cpu];
    if op == super::sysno::BARE_GRANT {
        if i != 0 {
            return Err(8);
        }
        let j = index(pid);
        if j == 0
            || !live(pid)
            || !leader(j)
            || shm::closed(pid)
            || stopping(j)
            || DIR[j].held.load(Acquire) == 0
        {
            return Err(3);
        }
        if owner.load(Relaxed) != NONE || OWNER.iter().any(|o| o.load(Relaxed) == pid) {
            return Err(2);
        }
        owner.store(pid, Release);
        return Ok(0);
    }
    if !leader(i) || owner.load(Acquire) != DIR[i].pid.load(Acquire) {
        return Err(8);
    }
    if L3[cpu].load(Relaxed) != 0 {
        return Err(2);
    }
    let root = unsafe { (*tcb(i)).root & 0xffff_ffff };
    let l3 = ram::take(1).ok_or(12u64)?;
    let va = unsafe {
        ptr::write_bytes(l3 as *mut u8, 0, 4096);
        aspace::bare_link(root, l3, pa, false)
    };
    ROOT[cpu].store(root, Relaxed);
    L3[cpu].store(l3 as u64, Release);
    Ok(va)
}

// Only queried inside the dynamic transaction. The active lease pins both pages.
pub(super) fn level(i: usize, cpu: usize) -> Option<u64> {
    if OWNER.get(cpu)?.load(Acquire) != DIR[i].pid.load(Acquire) || L3[cpu].load(Acquire) == 0 {
        return None;
    }
    let pa = crate::secondary::base(cpu)?;
    let word = |k: usize| unsafe { (&*(pa as *const A).add(k)).load(Acquire) };
    let n = word(576).wrapping_sub(word(577));
    Some(u64::from((1..=32).contains(&n)) | 2 * u64::from(word(512).wrapping_sub(word(513)) < 32))
}
