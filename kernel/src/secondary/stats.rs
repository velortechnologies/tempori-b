//! No allocation, RPC, remote TCB reads or locks. Only the local CPU writes
//! its rows, with interrupts masked. TID records are reset before publication.
use super::*;
use kernel::accounting::{self as a, State};
use kernel::runqueue::{IDLE, N};

#[repr(align(128))]
struct Bank {
    cpu: a::Cpu,
    irq: [a::Irq; 1024],
}
static BANK: [Bank; MAX_CPUS] = [const {
    Bank {
        cpu: a::Cpu::zero(),
        irq: [const { a::Irq::zero() }; 1024],
    }
}; MAX_CPUS];
#[repr(align(128))]
struct Thread(a::Task);
static THREAD: [Thread; N] = [const { Thread(a::Task::zero()) }; N];

#[inline(always)]
pub(crate) fn ticks() -> u64 {
    let t;
    unsafe { asm!("isb","mrs {},cntpct_el0",out(reg)t,options(nostack)) }
    t
}
pub(crate) struct Interrupt {
    cpu: usize,
    id: usize,
    start: u64,
}
impl Interrupt {
    pub(crate) fn start(start: u64, id: u32) -> Self {
        Self {
            cpu: sched::cpu_id(),
            id: id as usize,
            start,
        }
    }
}
impl Drop for Interrupt {
    fn drop(&mut self) {
        let elapsed = ticks().wrapping_sub(self.start);
        if let Some(row) = BANK[self.cpu].irq.get(self.id) {
            row.edit(|v| a::irq(v, elapsed));
        }
    }
}
pub(crate) fn static_point(idle: bool, switch: bool, preempt: bool, ready: u64, blocked: u64) {
    let now = ticks();
    BANK[sched::cpu_id()]
        .cpu
        .edit(|v| a::cpu(v, now, idle, switch, preempt, ready, blocked));
}
pub(super) fn reset(i: usize) {
    THREAD[i].0.edit(|v| *v = [0; 8])
}
pub(super) fn yielded(i: usize) {
    THREAD[i].0.edit(|v| v[4] = v[4].wrapping_add(1))
}
pub(super) struct Decision {
    pub from: usize,
    pub next: usize,
    pub previous: u64,
    pub ready: u64,
    pub blocked: u64,
    pub boosts: u64,
    pub voluntary: bool,
}
impl Decision {
    pub fn record(self) {
        let Self {
            from,
            next,
            previous,
            ready,
            blocked,
            boosts,
            voluntary,
        } = self;
        let now = ticks();
        let switched = from != next;
        let preempt = switched && !voluntary && from < N && ready & (1 << from) != 0;
        let mut changed = (previous ^ ready) | boosts;
        if switched {
            changed |= ((1 << from) | (1 << next)) & ((1 << N) - 1)
        }
        while changed != 0 {
            let i = changed.trailing_zeros() as usize;
            changed &= changed - 1;
            let state = if i == next {
                State::Running
            } else if ready & (1 << i) != 0 {
                State::Ready
            } else {
                State::Off
            };
            THREAD[i]
                .0
                .edit(|v| a::task(v, now, state, i == from && preempt, boosts & (1 << i) != 0))
        }
        BANK[sched::cpu_id()].cpu.edit(|v| {
            a::cpu(
                v,
                now,
                next == IDLE,
                switched,
                preempt,
                ready.count_ones() as u64,
                blocked,
            )
        });
    }
}
pub(super) fn task(i: usize) -> Result<[u64; 8], u64> {
    let (row, now) = THREAD[i].0.read(ticks).ok_or(2u64)?;
    Ok(a::task_sample(row, now))
}
pub(super) fn query(cpu: u64, irq: Option<u64>) -> Result<[u64; 8], u64> {
    let id = cpu as usize;
    let bank = BANK.get(id).ok_or(3u64)?;
    if id != 0 {
        if ONLINE[id].load(Acquire) == 0 {
            return Err(3);
        }
        if REPORTS[id].role.load(Acquire) == 4 {
            return Err(8);
        }
    }
    if let Some(n) = irq {
        let record = bank.irq.get(n as usize).ok_or(3u64)?;
        let ([count, total, max], _) = record.read(|| 0).ok_or(2u64)?;
        Ok([
            cpu,
            n,
            count,
            total,
            max,
            time::freq(),
            kernel::bsp::PPI_ARCH_TIMER as u64,
            kernel::bsp::gic::MAIL_SGI as u64,
        ])
    } else {
        let (row, now) = bank.cpu.read(ticks).ok_or(2u64)?;
        Ok(a::cpu_sample(row, now))
    }
}
