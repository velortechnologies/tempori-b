//! Read-only v1. One record per transaction. Never borrow another CPU's TCB.
use super::*;
use kernel::bsp::aspace;
type Row = [u64; 8];

fn system() -> Row {
    let mut roles = 0;
    let mut count = 1;
    for (id, r) in REPORTS.iter().enumerate().skip(1) {
        let role = r.role.load(Acquire) as u64;
        roles |= role << (id * 8);
        count += u64::from(role != 0);
    }
    [
        1,
        ram::uptime_ns(),
        count,
        roles,
        N as u64,
        env!("CARGO_PKG_VERSION_MAJOR").parse().unwrap(),
        env!("CARGO_PKG_VERSION_MINOR").parse().unwrap(),
        env!("CARGO_PKG_VERSION_PATCH").parse().unwrap(),
    ]
}

fn mapping(root: u64, cursor: u64, pid: u64) -> Result<Row, u64> {
    #[cfg(any(board = "rpi4", board = "rpi_zero2w"))]
    let _ = pid;
    if cursor >= 49 * 512 {
        return Err(3);
    }
    let bank = cursor as usize / 512;
    let kind = match bank {
        0 => 1,
        1 => 2,
        2..=17 => 3,
        32..=47 => 4,
        #[cfg(any(board = "rpi4", board = "rpi_zero2w"))]
        48 => return Ok([0; 8]),
        #[cfg(board = "qemu_virt")]
        48 => match driver::device(pid) {
            Some(kernel::driver_policy::UART) => 5,
            Some(kernel::driver_policy::FW) => 6,
            _ => return Ok([0; 8]),
        },
        _ => return Err(3),
    };
    let next = match bank {
        17 => 32 * 512,
        48 => 0,
        _ => (bank + 1) * 512,
    } as u64;
    let mut row = [0; 8];
    row[0] = next;
    // A hole advances directly to the next bank, not a scan of all tables.
    if let Some((lo, hi, flags)) =
        unsafe { aspace::inspect_range(root, bank, cursor as usize % 512) }
    {
        if hi < 512 {
            row[0] = (bank * 512 + hi) as u64;
        }
        row[1] = aspace::USER_GIB4_BASE + ((bank * 512 + lo) as u64) * 4096;
        row[2] = ((hi - lo) * 4096) as u64;
        row[3] = flags;
        row[4] = kind;
    }
    Ok(row)
}

#[deny(unreachable_patterns)]
fn query(i: usize, op: u64, p: u64, k: u64, lock: &mut Guard) -> Result<Row, u64> {
    if op == super::sysno::INSPECT_SCHEDULER || op == super::sysno::INSPECT_IRQ {
        if i != 0 {
            return Err(8);
        }
        if op == super::sysno::INSPECT_SCHEDULER && k != 0 {
            return Err(3);
        }
        return stats::query(p, (op == super::sysno::INSPECT_IRQ).then_some(k));
    }
    if op == super::sysno::INSPECT_SYSTEM && p == 0 && k == 0 {
        return Ok(system());
    }
    if op == super::sysno::INSPECT_MEMORY && p == 0 && k == 0 {
        if i != 0 {
            return Err(8);
        }
        let (objects, pages) = shm::usage(lock);
        return Ok([
            4096,
            kernel::hal::ram_bytes() as u64,
            ram::initial() as u64,
            ram::free() as u64,
            crate::heap::RAM.used_pages() as u64,
            crate::heap::RAM.cached_live() as u64,
            objects,
            pages,
        ]);
    }
    if i != 0 && DIR[group(i)].pid.load(Acquire) != p {
        return Err(8);
    }
    let j = index(p);
    let r = &DIR[j];
    let state = r.state.load(Acquire);
    if state == EMPTY || !leader(j) || r.pid.load(Acquire) != p {
        return Err(3);
    }
    match op {
        super::sysno::INSPECT_PROCESS if k == 0 => {
            let count = (0..N)
                .filter(|&t| DIR[t].state.load(Acquire) != EMPTY && group(t) == j)
                .count();
            Ok([
                p,
                state,
                r.cpu.load(Acquire),
                r.cpus.load(Acquire),
                count as u64,
                r.held.load(Acquire),
                r.base.load(Acquire),
                r.effective.load(Acquire),
            ])
        }
        super::sysno::INSPECT_THREAD if k < N as u64 => {
            let t = &DIR[k as usize];
            let s = t.state.load(Acquire);
            if s == EMPTY || group(k as usize) != j {
                return Err(3);
            }
            Ok([
                t.pid.load(Acquire),
                p,
                s,
                t.cpu.load(Acquire),
                t.base.load(Acquire),
                t.effective.load(Acquire),
                t.held.load(Acquire),
                t.detached.load(Acquire),
            ])
        }
        super::sysno::INSPECT_THREAD_STATS => {
            let t = index(k);
            if DIR[t].state.load(Acquire) == EMPTY || group(t) != j || DIR[t].pid.load(Acquire) != k
            {
                return Err(3);
            }
            stats::task(t)
        }
        super::sysno::INSPECT_HEAP | super::sysno::INSPECT_MAPPING => {
            // HEAPS release-publishes initialized tables. cleanup sets CLOSED
            // under this same guard before dropping any heap or image page.
            if shm::closed(p) {
                return Err(2);
            }
            let root = unsafe { el0::inspect_root(j) }.ok_or(2u64)?;
            if op == super::sysno::INSPECT_MAPPING {
                return mapping(root, k, p);
            }
            if k != 0 {
                return Err(3);
            }
            let (free, ext) = unsafe { el0::inspect_heap(j) };
            let (grants, mapped) = shm::process_usage(lock, p);
            Ok([p, free, ext, grants, mapped, 0, 0, 0])
        }
        _ => Err(3),
    }
}
pub(super) fn call(i: usize, op: u64, p: u64, k: u64, out: u64) -> Result<u64, u64> {
    let mut lock = transaction();
    let row = query(i, op, p, k, &mut lock)?;
    let mut packet = Packet::EMPTY;
    packet.len = 64;
    for (chunk, v) in packet.data.chunks_exact_mut(8).zip(row) {
        chunk.copy_from_slice(&v.to_le_bytes())
    }
    if !el0::job_output(group(i), out, 64, &packet) {
        return Err(3);
    }
    Ok(64)
}
