//! Dynamic profile only. Individual records, not an atomic system snapshot.
//! Errors: 2 address space unavailable, 3 absent/invalid, 8 denied.
use super::Selector;
use super::{caps::invoke, process::Pid};
fn read(op: Selector, p: Pid, k: u64) -> Result<[u64; 8], u64> {
    let mut row = [0u64; 8];
    match invoke(op, p, k, row.as_mut_ptr() as u64)? {
        64 => Ok(row),
        _ => Err(3),
    }
}
#[derive(Clone, Copy, Debug)]
pub struct System {
    pub abi: u64,
    pub uptime_ns: u64,
    pub cpus: u64,
    pub roles: u64,
    pub slots: u64,
    pub version: [u64; 3],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Boot,
    Shared,
    Isolated,
    Dedicated,
    Bare,
}
impl System {
    pub fn role(&self, cpu: u64) -> Option<Role> {
        if cpu >= self.cpus || cpu >= 8 {
            return None;
        }
        match (self.roles >> (8 * cpu)) & 255 {
            0 if cpu == 0 => Some(Role::Boot),
            1 => Some(Role::Shared),
            2 => Some(Role::Isolated),
            3 => Some(Role::Dedicated),
            4 => Some(Role::Bare),
            _ => None,
        }
    }
}
pub fn system() -> Result<System, u64> {
    let [abi, uptime_ns, cpus, roles, slots, a, b, c] = read(Selector::INSPECT_SYSTEM, 0, 0)?;
    if abi != 1 {
        return Err(3);
    }
    Ok(System {
        abi,
        uptime_ns,
        cpus,
        roles,
        slots,
        version: [a, b, c],
    })
}
#[derive(Clone, Copy, Debug)]
pub struct Memory {
    pub page_bytes: u64,
    pub ram_bytes: u64,
    pub initial_pages: u64,
    pub free_pages: u64,
    pub arena_pages: u64,
    pub cached_live: u64,
    pub shm_objects: u64,
    pub shm_pages: u64,
}
pub fn memory() -> Result<Memory, u64> {
    let [
        page_bytes,
        ram_bytes,
        initial_pages,
        free_pages,
        arena_pages,
        cached_live,
        shm_objects,
        shm_pages,
    ] = read(Selector::INSPECT_MEMORY, 0, 0)?;
    Ok(Memory {
        page_bytes,
        ram_bytes,
        initial_pages,
        free_pages,
        arena_pages,
        cached_live,
        shm_objects,
        shm_pages,
    })
}
#[derive(Clone, Copy, Debug)]
pub struct Process {
    pub pid: Pid,
    pub state: u64,
    pub cpu: u64,
    pub cpu_mask: u64,
    pub threads: u64,
    pub held: bool,
    pub base: u64,
    pub effective: u64,
}
pub fn process(pid: Pid) -> Result<Process, u64> {
    let [pid, state, cpu, cpu_mask, threads, held, base, effective] =
        read(Selector::INSPECT_PROCESS, pid, 0)?;
    Ok(Process {
        pid,
        state,
        cpu,
        cpu_mask,
        threads,
        held: held != 0,
        base,
        effective,
    })
}
/// Supervisor only. Resolve slot to full PID before requesting details.
pub fn process_at(slot: u64) -> Result<Process, u64> {
    process(super::bird::entry(slot)?)
}
#[derive(Clone, Copy, Debug)]
pub struct Thread {
    pub tid: u64,
    pub pid: Pid,
    pub state: u64,
    pub cpu: u64,
    pub base: u64,
    pub effective: u64,
    pub held: bool,
    pub detached: bool,
}
pub fn thread_at(pid: Pid, slot: u64) -> Result<Thread, u64> {
    let [tid, pid, state, cpu, base, effective, held, detached] =
        read(Selector::INSPECT_THREAD, pid, slot)?;
    Ok(Thread {
        tid,
        pid,
        state,
        cpu,
        base,
        effective,
        held: held != 0,
        detached: detached != 0,
    })
}
pub fn thread(pid: Pid, tid: u64) -> Result<Thread, u64> {
    let t = thread_at(pid, tid % system()?.slots)?;
    if t.tid != tid { Err(3) } else { Ok(t) }
}
#[derive(Clone, Copy, Debug)]
pub struct Space {
    pub pid: Pid,
    pub small_free_bytes: u64,
    pub extent_pages: u64,
    pub grants: u64,
    pub shared_pages: u64,
}
pub fn space(pid: Pid) -> Result<Space, u64> {
    let [
        pid,
        small_free_bytes,
        extent_pages,
        grants,
        shared_pages,
        ..,
    ] = read(Selector::INSPECT_HEAP, pid, 0)?;
    Ok(Space {
        pid,
        small_free_bytes,
        extent_pages,
        grants,
        shared_pages,
    })
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    ImageAndMainStack,
    Heap,
    WorkerStack,
    Shared,
    Mmio,
    Dma,
}
#[derive(Clone, Copy, Debug)]
pub struct Mapping {
    pub base: u64,
    pub bytes: u64,
    pub flags: u64,
    pub kind: Kind,
}
pub struct Mappings {
    pid: Pid,
    cursor: Option<u64>,
}
pub fn mappings(pid: Pid) -> Mappings {
    Mappings {
        pid,
        cursor: Some(0),
    }
}
impl Iterator for Mappings {
    type Item = Result<Mapping, u64>;
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let k = self.cursor.take()?;
            let [next, base, bytes, flags, kind, ..] =
                match read(Selector::INSPECT_MAPPING, self.pid, k) {
                    Ok(r) => r,
                    Err(e) => return Some(Err(e)),
                };
            if next != 0 && next <= k {
                return Some(Err(3));
            }
            self.cursor = (next != 0).then_some(next);
            let kind = match kind {
                0 => continue,
                1 => Kind::ImageAndMainStack,
                2 => Kind::Heap,
                3 => Kind::WorkerStack,
                4 => Kind::Shared,
                5 => Kind::Mmio,
                6 => Kind::Dma,
                _ => return Some(Err(3)),
            };
            return Some(Ok(Mapping {
                base,
                bytes,
                flags,
                kind,
            }));
        }
    }
}

/// Live totals in architectural counter ticks. Includes the running interval.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scheduler {
    pub busy: u64,
    pub idle: u64,
    pub switches: u64,
    pub preemptions: u64,
    pub runnable: u64,
    pub blocked: u64,
    pub peak_runnable: u64,
    pub sampled_at: u64,
}
pub fn scheduler(cpu: u64) -> Result<Scheduler, u64> {
    let [
        busy,
        idle,
        switches,
        preemptions,
        runnable,
        blocked,
        peak_runnable,
        sampled_at,
    ] = read(Selector::INSPECT_SCHEDULER, cpu, 0)?;
    Ok(Scheduler {
        busy,
        idle,
        switches,
        preemptions,
        runnable,
        blocked,
        peak_runnable,
        sampled_at,
    })
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Irq {
    pub cpu: u64,
    pub id: u64,
    pub count: u64,
    pub total_ticks: u64,
    pub max_ticks: u64,
    pub frequency: u64,
    pub timer_id: u64,
    pub ipi_id: u64,
}
/// GICv3: 1023 is the spurious acknowledgment bucket.
pub fn irq(cpu: u64, id: u64) -> Result<Irq, u64> {
    let [
        cpu,
        id,
        count,
        total_ticks,
        max_ticks,
        frequency,
        timer_id,
        ipi_id,
    ] = read(Selector::INSPECT_IRQ, cpu, id)?;
    Ok(Irq {
        cpu,
        id,
        count,
        total_ticks,
        max_ticks,
        frequency,
        timer_id,
        ipi_id,
    })
}
pub fn ticks_to_ns(ticks: u64, hz: u64) -> Option<u64> {
    let ns = (u128::from(ticks) * 1_000_000_000).checked_div(u128::from(hz))?;
    u64::try_from(ns).ok()
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThreadStats {
    pub cpu_ticks: u64,
    pub ready_ticks: u64,
    pub starts: u64,
    pub preemptions: u64,
    pub yields: u64,
    pub boosts: u64,
    pub sampled_at: u64,
    pub state: u64,
}
pub fn thread_stats(pid: Pid, tid: u64) -> Result<ThreadStats, u64> {
    let [
        cpu_ticks,
        ready_ticks,
        starts,
        preemptions,
        yields,
        boosts,
        sampled_at,
        state,
    ] = read(Selector::INSPECT_THREAD_STATS, pid, tid)?;
    Ok(ThreadStats {
        cpu_ticks,
        ready_ticks,
        starts,
        preemptions,
        yields,
        boosts,
        sampled_at,
        state,
    })
}
