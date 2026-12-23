//! Opt-in native supervisor. Only the owning PE touches its TCB, ready
//! queue and switch data. The fixed directory contains publication records,
//! not runnable threads. CPU0 and reserved PEs keep the static scheduler.
use super::stats;
use super::{GO, MAX_CPUS, REPORTS, RESULTS, notify};
use crate::sysno;
use crate::{el0, native, ram, sched, time};
use core::{
    arch::{asm, global_asm},
    ptr,
    sync::atomic::{AtomicU64 as A, Ordering::*},
};
use kernel::{
    mail::{Packet, Slot},
    runqueue::{EDF, IDLE, N, RR, Ready, inherit},
};
mod bare_client;
pub(crate) mod bpoll;
pub(crate) mod console;
#[cfg(any(board = "qemu_virt", board = "rpi_zero2w"))]
pub(crate) mod driver;
#[cfg(any(board = "rpi4", board = "rpi_zero2w"))]
pub(crate) mod header;
mod inspect;
mod shm;
mod threads;
#[cfg(any(board = "qemu_virt", board = "rpi_zero2w"))]
pub(crate) mod usb;
#[cfg(board = "qemu_virt")]
pub(crate) mod virtio;
pub(crate) use threads::drain;
pub(crate) fn release_shm(i: usize) {
    #[cfg(any(board = "rpi4", board = "rpi_zero2w"))]
    header::cleanup(i);
    #[cfg(board = "qemu_virt")]
    virtio::cleanup(i);
    #[cfg(any(board = "qemu_virt", board = "rpi_zero2w"))]
    usb::cleanup(i);
    shm::cleanup(i);
    #[cfg(any(board = "qemu_virt", board = "rpi_zero2w"))]
    driver::cleanup(i)
}
use threads::{group, leader};
const EMPTY: u64 = 0;
const START: u64 = 1;
const RUN: u64 = 2;
const EXIT: u64 = 3;
const DONE: u64 = 4;
const NONE: u64 = u64::MAX;
const QUANTUM: u64 = 1_000_000;
pub static ENABLED: A = A::new(0);
static OWNED: [A; MAX_CPUS] = [const { A::new(0) }; MAX_CPUS];
static TICK: [A; MAX_CPUS] = [const { A::new(0) }; MAX_CPUS];
pub fn timer_irq() {
    TICK[sched::cpu_id()].fetch_add(1, Relaxed);
}
static ACTIVE: [A; MAX_CPUS] = [const { A::new(0) }; MAX_CPUS];
static mut FS: Option<kernel::ramfs::RamFs<'static>> = None;
struct Record {
    leader: A,
    cpus: A,
    detached: A,
    cancel: A,
    key: A,
    pid: A,
    state: A,
    cpu: A,
    pa: A,
    base: A,
    effective: A,
    stop: A,
    result: A,
    signals: A,
    wait: A,
    sending: A,
    peer: A,
    kill_right: A,
    held: A,
}
static DIR: [Record; N] = [const {
    Record {
        leader: A::new(0),
        cpus: A::new(0),
        detached: A::new(0),
        cancel: A::new(0),
        key: A::new(0),
        pid: A::new(0),
        state: A::new(EMPTY),
        cpu: A::new(0),
        pa: A::new(0),
        base: A::new(0),
        effective: A::new(0),
        stop: A::new(0),
        result: A::new(0),
        signals: A::new(0),
        wait: A::new(NONE),
        sending: A::new(0),
        peer: A::new(NONE),
        kill_right: A::new(NONE),
        held: A::new(0),
    }
}; N];
static BOXES: [[Slot; N]; N] = [const { [const { Slot::empty() }; N] }; N];
fn index(p: u64) -> usize {
    (p as usize) & (N - 1)
}
fn live(p: u64) -> bool {
    let r = &DIR[index(p)];
    matches!(r.state.load(Acquire), START | RUN) && r.pid.load(Acquire) == p
}
fn poke(i: usize) {
    notify(DIR[i].cpu.load(Acquire) as usize);
}
/// Passes a device event to the PE of its owner. Returns whether that is this PE, which then has to
/// reschedule itself.
fn hand_over(cpu: usize) -> bool {
    let here = cpu == sched::cpu_id();
    if !here {
        notify(cpu);
    }
    here
}
fn peers() {
    for cpu in 1..MAX_CPUS {
        if ACTIVE[cpu].load(Acquire) != 0 {
            notify(cpu);
        }
    }
}
#[repr(C, align(16))]
struct Fp([u64; 68]);
impl Fp {
    const fn zero() -> Self {
        Self([0; 68])
    }
}
global_asm!(include_str!("dynamic-fp.s"));
unsafe extern "C" {
    fn dyn_fp_save(p: *mut Fp);
    fn dyn_fp_load(p: *const Fp);
}
#[derive(Clone, Copy)]
enum Block {
    Poll(u64, u64),
    Console,
    Any([u64; 4]),
    #[cfg(board = "qemu_virt")]
    Virtio,
    #[cfg(any(board = "qemu_virt", board = "rpi_zero2w"))]
    Irq,
    #[cfg(any(board = "qemu_virt", board = "rpi_zero2w"))]
    Usb,
    No,
    Signal(u64),
    Join(usize),
    Receive(u64),
    Send(u64),
    Sleep,
    Drain,
    Futex,
}
#[repr(C, align(16))]
struct Tcb {
    user_sp: u64,
    run: usize,
    pages: usize,
    sp: u64,
    root: u64,
    fp: Fp,
    policy: u8,
    preemptions: u64,
    due: u64,
    until: u64,
    block: Block,
    image: &'static [u8],
    arg: u64,
}
const _: () = assert!(size_of::<Tcb>() <= 4096);
struct Local {
    ready_mask: u64,
    q: Ready,
    current: usize,
    idle_sp: u64,
    idle_fp: Fp,
    reclaim: usize,
    slice: u64,
}
static mut CPU: [Local; MAX_CPUS] = [const {
    Local {
        ready_mask: 0,
        q: Ready::new(),
        current: IDLE,
        idle_sp: 0,
        idle_fp: Fp::zero(),
        reclaim: IDLE,
        slice: NONE,
    }
}; MAX_CPUS];
fn local() -> *mut Local {
    unsafe { ptr::addr_of_mut!(CPU[sched::cpu_id()]) }
}
fn tcb(i: usize) -> *mut Tcb {
    DIR[i].pa.load(Acquire) as *mut Tcb
}
pub fn active() -> bool {
    ACTIVE[sched::cpu_id()].load(Acquire) != 0
}
pub fn current() -> usize {
    unsafe { (*local()).current }
}
pub fn stopping(i: usize) -> bool {
    DIR[i].stop.load(Acquire) != 0
}
pub fn set_root(root: u64) {
    unsafe { (*tcb(current())).root = root }
}
pub unsafe fn boot(fs: &kernel::ramfs::RamFs<'_>, root: &[u8]) {
    // The immutable initrd, unlike the temporary node index, is permanently
    // reserved in ram::init. Copy the index, never retain a boot stack pointer.
    unsafe {
        ptr::addr_of_mut!(FS).write(Some(core::mem::transmute::<
            kernel::ramfs::RamFs<'_>,
            kernel::ramfs::RamFs<'static>,
        >(fs.clone())))
    };
    ENABLED.store(1, Release);
    // Role assignment is published later by start().
    create(
        0,
        root,
        #[cfg(board = "qemu_virt")]
        virtio::TEST.load(Acquire),
        #[cfg(any(board = "rpi4", board = "rpi_zero2w"))]
        0,
        1,
        16,
        RR,
        NONE,
        NONE,
        false,
    )
    .expect("dynamic root");
}
fn create(
    i: usize,
    path: &[u8],
    arg: u64,
    cpu: usize,
    priority: u8,
    policy: u8,
    due: u64,
    peer: u64,
    held: bool,
) -> Result<u64, u64> {
    let fs = unsafe { (*ptr::addr_of!(FS)).as_ref().unwrap() };
    let image = fs.read(path).map_err(|_| 3u64)?;
    kernel::program(image).map_err(|_| 3u64)?;
    let pid = next_id(i)?;
    let pa = ram::take(3).ok_or(12u64)?;
    unsafe {
        ptr::write_bytes(pa as *mut u8, 0, 12288);
        let sp = sched::new_frame(pa + 4096, 8192, worker);
        (pa as *mut Tcb).write(Tcb {
            sp,
            user_sp: 0,
            run: 0,
            pages: 0,
            root: 0,
            fp: Fp::zero(),
            policy,
            preemptions: 0,
            due,
            until: NONE,
            block: Block::No,
            image,
            arg,
        });
    }
    publish(i, i, pid, pa, cpu, priority, peer, held)
}
fn free_slot() -> Result<usize, u64> {
    (1..N)
        .find(|&k| DIR[k].state.load(Acquire) == EMPTY)
        .ok_or(2)
}
fn next_id(i: usize) -> Result<u64, u64> {
    if i == 0 {
        return Ok(0);
    }
    let id = DIR[i].pid.load(Acquire).checked_add(N as u64).ok_or(2u64)? | i as u64;
    if id == NONE { Err(2) } else { Ok(id) }
}
fn publish(
    i: usize,
    parent: usize,
    pid: u64,
    pa: usize,
    cpu: usize,
    priority: u8,
    peer: u64,
    held: bool,
) -> Result<u64, u64> {
    let r = &DIR[i];
    stats::reset(i);
    r.cpus.store(1 << cpu, Relaxed);
    r.leader.store(parent as u64, Relaxed);
    r.result.store(0, Relaxed);
    r.detached.store(0, Relaxed);
    r.cancel.store(0, Relaxed);
    r.key.store(0, Relaxed);
    r.pa.store(pa as u64, Relaxed);
    r.cpu.store(cpu as u64, Relaxed);
    r.pid.store(pid, Relaxed);
    r.stop.store(0, Relaxed);
    r.signals.store(0, Relaxed);
    r.base.store(priority as u64, Relaxed);
    r.effective.store(priority as u64, Relaxed);
    r.peer.store(peer, Relaxed);
    r.kill_right.store(NONE, Relaxed);
    r.held.store(held as u64, Relaxed);
    r.wait.store(NONE, Relaxed);
    r.state.store(START, Release);
    OWNED[cpu].fetch_or(1 << i, Release);
    if i != 0 {
        poke(i);
    }
    Ok(pid)
}
// Called from echo after CPU0 has completed the legacy bring-up checks.
pub fn takeover() -> ! {
    while GO.load(Acquire) == 0 {
        core::hint::spin_loop()
    }
    unsafe {
        asm!("msr daifset,#0xf","mrs x9,cpacr_el1","orr x9,x9,#0x300000","msr cpacr_el1,x9","isb","msr cntp_ctl_el0,xzr",out("x9") _,options(nostack))
    }
    ACTIVE[sched::cpu_id()].store(1, Release);
    unsafe { asm!("msr daifclr,#3", "isb", options(nostack)) }
    native::yield_cpu();
    loop {
        unsafe { asm!("wfi", options(nostack)) }
    }
}
extern "C" fn worker() -> ! {
    let i = current();
    let r = &DIR[i];
    let (image, arg) = unsafe { ((*tcb(i)).image, (*tcb(i)).arg) };
    let mut args = [0; 256];
    args[..8].copy_from_slice(&arg.to_le_bytes());
    args[8..16].copy_from_slice(&r.peer.load(Acquire).to_le_bytes());
    let status = if !leader(i) {
        unsafe {
            let tagged = (*tcb(i)).root;
            let status = el0::thread_enter(arg, (*tcb(i)).user_sp, tagged);
            threads::finish(i, tagged);
            status
        }
    } else {
        unsafe {
            el0::prepare_job(i, image, &args, 0);
            el0::run_job(i)
        }
    };
    unsafe { asm!("msr daifset,#0xf", options(nostack)) }
    bpoll::cleanup(i);
    if leader(i) && status == 5 {
        release_shm(i);
    }
    if stopping(i) {
        r.result.store(2 << 32, Release)
    } else if status != 1 {
        r.result
            .store(if status == 5 { 3 << 32 } else { 1 << 32 }, Release)
    }
    if i == 0 {
        for j in 1..N {
            if leader(j) && matches!(DIR[j].state.load(Acquire), START | RUN) {
                DIR[j].stop.store(1, Release);
                poke(j);
            }
        }
        for j in 1..N {
            if leader(j) && DIR[j].state.load(Acquire) != EMPTY {
                let _ = wait(0, Block::Join(j), NONE);
            }
        }
    }
    r.state.store(EXIT, Release);
    native::yield_cpu();
    unreachable!()
}
fn arm(when: u64) {
    unsafe {
        asm!("msr cntp_ctl_el0,xzr", "isb", options(nostack));
        if when != NONE {
            let delta = when.saturating_sub(time::monotonic_ns());
            let ticks = time::ns_interval_to_counter_ticks(delta, time::freq().max(1)).max(1);
            let until = time::counter().saturating_add(ticks);
            asm!("msr cntp_cval_el0,{}","msr cntp_ctl_el0,{}","isb",in(reg)until,in(reg)1u64,options(nostack));
        }
    }
}
// Level-triggered, non-consuming. Bits 4/5 denote peer closure.
fn events(i: usize, spec: [u64; 4]) -> u64 {
    let [a, b, signals, irq] = spec;
    #[cfg(board = "rpi4")]
    let _ = irq;
    let mut mask = 0;
    for (n, p) in [a, b].into_iter().enumerate() {
        if p == NONE {
            continue;
        }
        let j = index(p);
        if !live(p) {
            mask |= 16 << n
        }
        if DIR[j].pid.load(Acquire) == p && BOXES[j][i].ready() {
            mask |= 1 << n
        }
    }
    if DIR[i].signals.load(Acquire) & signals != 0 {
        mask |= 4
    }
    #[cfg(board = "qemu_virt")]
    if (irq == 1 && virtio::pending())
        || (irq == 2 && driver::ready())
        || (irq == 6 && usb::pending())
    {
        mask |= 8
    }
    #[cfg(board = "rpi_zero2w")]
    if irq == 6 && usb::pending() {
        mask |= 8
    }
    #[cfg(any(board = "rpi4", board = "rpi_zero2w"))]
    if header::lines::ready(i, irq) {
        mask |= 8
    }
    mask
}
fn wait_any(i: usize, spec: [u64; 4], deadline: u64) -> Result<u64, u64> {
    let [a, b, signals, irq] = spec;
    if a == b && (a != NONE || signals == 0 && irq == 0) {
        return Err(3);
    }
    if irq != 0 && !bpoll::irq_exists(irq) {
        return Err(3);
    }
    {
        let _lock = transaction();
        for p in [a, b] {
            if p != NONE {
                channel(i, p)?;
            }
        }
        if irq != 0 && !bpoll::irq_ok(i, irq) {
            return Err(8);
        }
    }
    loop {
        wait(i, Block::Any(spec), deadline)?;
        let bits = events(i, spec);
        if bits != 0 {
            return Ok(bits);
        }
    }
}
fn ready(i: usize, b: Block) -> bool {
    match b {
        Block::Poll(p, v) => bpoll::ready(i, p, v),
        Block::Console => console::ready(),
        Block::Any(spec) => events(i, spec) != 0,
        #[cfg(board = "qemu_virt")]
        Block::Virtio => virtio::pending(),
        #[cfg(any(board = "qemu_virt", board = "rpi_zero2w"))]
        Block::Irq => driver::ready(),
        #[cfg(any(board = "qemu_virt", board = "rpi_zero2w"))]
        Block::Usb => usb::pending(),
        Block::No => true,
        Block::Signal(mask) => DIR[i].signals.load(Acquire) & mask != 0,
        Block::Join(j) => DIR[j].state.load(Acquire) == DONE,
        Block::Receive(p) => !live(p) || BOXES[index(p)][i].ready(),
        Block::Send(p) => !live(p) || !BOXES[i][index(p)].ready(),
        Block::Drain => threads::drained(i),
        Block::Futex => {
            let owner = DIR[i].wait.load(Acquire);
            DIR[i].key.load(Acquire) == 0 || (owner != NONE && !live(owner))
        }
        Block::Sleep => false,
    }
}
// Called on a PE-private IRQ stack with local interrupts masked. The old
// kernel stack remains live until a subsequent exception on the new stack.
pub unsafe fn dispatch(voluntary: bool) {
    unsafe {
        let l = &mut *local();
        let cpu = sched::cpu_id();
        if l.reclaim < N {
            let j = core::mem::replace(&mut l.reclaim, IDLE);
            let r = &DIR[j];
            OWNED[cpu].fetch_and(!(1 << j), Release);
            ram::give(r.pa.swap(0, AcqRel) as usize, 3);
            threads::complete(j);
            if j == 0 {
                if r.result.load(Acquire) != 0 {
                    kernel::bsp::uart::puts("dyn: root error ");
                    kernel::bsp::uart::put_u64_decimal(r.result.load(Acquire));
                    kernel::bsp::uart::puts("\n");
                }
                RESULTS[0].store(if r.result.load(Acquire) == 0 { 1 } else { 3 }, Release);
            } else {
                peers()
            }
        }
        let now = time::monotonic_ns();
        let from = l.current;
        let mut alarm = NONE;
        let mut pri = [0; N];
        let mut pid = [NONE; N];
        let mut wait = [NONE; N];
        for (i, r) in DIR.iter().enumerate() {
            if matches!(r.state.load(Acquire), START | RUN) {
                pri[i] = r.base.load(Acquire) as u8;
                pid[i] = r.pid.load(Acquire);
                wait[i] = r.wait.load(Acquire);
            }
        }
        let effective = inherit(pri, pid, wait);
        let (mut mask, mut blocked, mut boosts) = (0u64, 0u64, 0u64);
        let owned = OWNED[cpu].load(Acquire);
        for (i, r) in DIR.iter().enumerate() {
            if owned & (1 << i) == 0 {
                continue;
            }
            let state = r.state.load(Acquire);
            if state == EMPTY || state == DONE || r.cpu.load(Acquire) != cpu as u64 {
                continue;
            }
            if state == EXIT {
                l.q.remove(i);
                assert_eq!(i, from);
                l.reclaim = i;
                notify(cpu);
                continue;
            }
            if state == START {
                r.state.store(RUN, Release)
            }
            let t = &mut *tcb(i);
            let stop = stopping(i);
            if (matches!(t.block, Block::Drain) && !threads::drained(i))
                || (!stop
                    && (r.held.load(Acquire) != 0
                        || (!ready(i, t.block) && now < t.until && r.cancel.load(Acquire) == 0)))
            {
                l.q.remove(i);
                blocked += 1;
                alarm = alarm.min(t.until);
                continue;
            }
            let p = if stop {
                31
            } else {
                effective[i].max(r.base.load(Acquire) as u8)
            };
            mask |= 1 << i;
            if !stop && p as u64 > r.effective.load(Relaxed) {
                boosts |= 1 << i;
            }
            r.effective.store(p as u64, Release);
            l.q.put(i, p, if stop { 0 } else { t.due });
        }
        let expired = now >= l.slice && l.slice != NONE;
        if expired && from < N {
            (*tcb(from)).preemptions += 1;
        }
        if voluntary || expired {
            l.q.rotate(from)
        }
        let next = l.q.first();
        stats::Decision {
            from,
            next,
            previous: l.ready_mask,
            ready: mask,
            blocked,
            boosts,
            voluntary,
        }
        .record();
        l.ready_mask = mask;
        if next != from {
            let (old, fp) = if from == IDLE {
                (&raw mut l.idle_sp, &raw mut l.idle_fp)
            } else {
                (&raw mut (*tcb(from)).sp, &raw mut (*tcb(from)).fp)
            };
            let (sp, root, newfp) = if next == IDLE {
                (l.idle_sp, 0, &raw const l.idle_fp)
            } else {
                let t = tcb(next);
                ((*t).sp, (*t).root, &raw const (*t).fp)
            };
            dyn_fp_save(fp);
            dyn_fp_load(newfp);
            sched::switch_dynamic(old, sp, root);
            l.current = next;
            // A stopped process may have a previously preempted EL0 frame.
            if next < N && stopping(next) {
                notify(cpu);
            }
        }
        if next != IDLE && (*tcb(next)).policy == RR && l.q.contested(next) {
            if from != next || expired || voluntary || l.slice == NONE {
                l.slice = now + QUANTUM
            }
        } else {
            l.slice = NONE
        }
        arm(alarm.min(l.slice))
    }
}

fn park(b: Block, until: u64) {
    let t = tcb(current());
    unsafe {
        (*t).until = until;
        (*t).block = b;
    }
    native::yield_cpu();
    unsafe {
        (*t).until = NONE;
        (*t).block = Block::No;
    }
}
fn wait(i: usize, b: Block, until: u64) -> Result<(), u64> {
    loop {
        if stopping(i) || DIR[i].cancel.load(Acquire) != 0 {
            return Err(7);
        }
        if ready(i, b) {
            return Ok(());
        }
        if time::monotonic_ns() >= until {
            return Err(6);
        }
        park(b, until)
    }
}
static SERIAL: A = A::new(0);
struct Guard;
impl Drop for Guard {
    fn drop(&mut self) {
        SERIAL.store(0, Release)
    }
}
fn transaction() -> Guard {
    // All holders run in masked SVC context and never block or issue SVC.
    while SERIAL
        .compare_exchange_weak(0, 1, Acquire, Relaxed)
        .is_err()
    {
        core::hint::spin_loop()
    }
    Guard
}
fn channel(i: usize, p: u64) -> Result<usize, u64> {
    let j = index(p);
    if i == j || !live(p) {
        return Err(3);
    }
    if group(i) != group(j) && (!leader(i) || !leader(j)) {
        return Err(8);
    }
    if group(i) != group(j)
        && i != 0
        && j != 0
        && DIR[i].peer.load(Acquire) != p
        && DIR[j].peer.load(Acquire) != DIR[i].pid.load(Acquire)
    {
        return Err(8);
    }
    Ok(j)
}
// All edge insertions and mailbox transitions are serialized. An edge
// satisfied by a queued word or freed lane is no longer a dependency.
fn link(i: usize, p: u64, sending: u64) -> Result<(), u64> {
    let mut edge = p;
    for _ in 0..N {
        if !live(edge) {
            break;
        }
        let at = index(edge);
        if at == i {
            return Err(9);
        }
        let next = DIR[at].wait.load(Acquire);
        if next == NONE {
            break;
        }
        let j = index(next);
        if if DIR[at].sending.load(Acquire) == 2 {
            false
        } else if DIR[at].sending.load(Acquire) != 0 {
            !BOXES[at][j].ready()
        } else {
            BOXES[j][at].ready()
        } {
            break;
        }
        edge = next;
    }
    DIR[i].sending.store(sending, Release);
    DIR[i].wait.store(p, Release);
    Ok(())
}
fn blocked(i: usize, b: Block, until: u64) -> Result<(), u64> {
    peers();
    let result = wait(i, b, until);
    DIR[i].wait.store(NONE, Release);
    peers();
    result
}
fn send(i: usize, p: u64, value: u64, deadline: Option<u64>) -> Result<u64, u64> {
    let mut packet = Packet::EMPTY;
    packet.len = 8;
    packet.data[..8].copy_from_slice(&value.to_le_bytes());
    loop {
        let until;
        {
            let _g = transaction();
            let j = channel(i, p)?;
            if BOXES[i][j].send(&packet).is_ok() {
                poke(j);
                return Ok(0);
            }
            until = deadline.ok_or(2u64)?;
            link(i, p, 1)?;
        }
        blocked(i, Block::Send(p), until)?;
    }
}
fn recv(i: usize, p: u64, until: u64) -> Result<u64, u64> {
    let j;
    {
        let _g = transaction();
        let k = index(p);
        if DIR[k].pid.load(Acquire) == p
            && DIR[k].state.load(Acquire) != EMPTY
            && let Ok(packet) = BOXES[k][i].recv()
        {
            poke(k);
            return Ok(u64::from_le_bytes(packet.data[..8].try_into().unwrap()));
        }
        j = channel(i, p)?;
        link(i, p, 0)?;
    }
    blocked(i, Block::Receive(p), until)?;
    let _g = transaction();
    if DIR[j].pid.load(Acquire) != p {
        return Err(3);
    }
    let packet = BOXES[j][i].recv().map_err(|_| 4u64)?;
    poke(j);
    Ok(u64::from_le_bytes(packet.data[..8].try_into().unwrap()))
}
#[deny(unreachable_patterns)]
fn invoke(i: usize, op: u64, a: u64, b: u64, c: u64, d: u64, e: u64) -> Result<u64, u64> {
    let me = &DIR[i];
    let j = index(a);
    let r = &DIR[j];
    match op {
        sysno::CLOCK_NS => Ok(time::monotonic_ns()),
        sysno::SCHED_PREEMPTIONS => Ok(unsafe { (*tcb(i)).preemptions }),
        sysno::TASK_PRIORITY => Ok(me.effective.load(Acquire)),
        sysno::HEAP_ALLOC..=sysno::HEAP_GROWTH_BYTES => {
            let _g = transaction();
            Ok(el0::heap_call(group(i), op, a, b))
        }
        sysno::THREAD_SPAWN => threads::spawn(i, a, b, c, d),
        sysno::THREAD_JOIN..=sysno::THREAD_RESUME => threads::manage(i, op, a, b),
        sysno::THREAD_ID => Ok(me.pid.load(Acquire)),
        sysno::THREAD_CANCELLED => Ok(me.cancel.load(Acquire)),
        sysno::FUTEX_WAIT | sysno::FUTEX_LOCK_WAIT => {
            threads::futex(i, a, b, c, op == sysno::FUTEX_LOCK_WAIT)
        }
        sysno::FUTEX_WAKE => threads::wake(i, a, b),
        sysno::PROC_PID => Ok(DIR[group(i)].pid.load(Acquire)),
        sysno::PROC_INFO if (i == 0 || group(i) == j) && leader(j) => {
            if r.pid.load(Acquire) != a || r.state.load(Acquire) == EMPTY {
                return Err(3);
            }
            Ok((r.cpu.load(Acquire) << 8) | r.state.load(Acquire))
        }
        sysno::PROC_ENTRY if i == 0 => {
            if a < N as u64 && leader(j) && r.state.load(Acquire) != EMPTY {
                Ok(r.pid.load(Acquire))
            } else {
                Err(3)
            }
        }
        sysno::PROC_SPAWN if i == 0 => {
            let _g = transaction();
            let mut path = Packet::EMPTY;
            if b == 0 || b > 255 || !el0::job_input(i, a, b, &mut path) {
                return Err(3);
            }
            let cpu = (d & 255) as usize;
            let pri = ((d >> 8) & 255) as u8;
            let policy = ((d >> 16) & 255) as u8;
            let due = if policy == EDF {
                time::monotonic_ns().checked_add(d >> 32).ok_or(3u64)?
            } else {
                NONE
            };
            if cpu == 0
                || cpu >= MAX_CPUS
                || REPORTS[cpu].role.load(Acquire) != 1
                || pri > 31
                || policy > EDF
                || d & 0xfe000000 != 0
                || (policy == EDF && (d >> 32) == 0)
                || (e != NONE && (!live(e) || !leader(index(e))))
            {
                return Err(3);
            }
            let slot = (1..N)
                .find(|&k| DIR[k].state.load(Acquire) == EMPTY)
                .ok_or(2u64)?;
            create(
                slot,
                &path.data[..b as usize],
                c,
                cpu,
                pri,
                policy,
                due,
                e,
                d & (1 << 24) != 0,
            )
        }
        sysno::PROC_RESUME if i == 0 && j != 0 && leader(j) && live(a) => {
            r.held.store(0, Release);
            poke(j);
            Ok(0)
        }
        sysno::PROC_GRANT_CPU if i == 0 && j != 0 => {
            let _guard = transaction();
            if !live(a)
                || !leader(j)
                || r.held.load(Acquire) == 0
                || b == 0
                || b >= MAX_CPUS as u64
                || REPORTS[b as usize].role.load(Acquire) != 1
            {
                return Err(3);
            }
            r.cpus.fetch_or(1 << b, Release);
            Ok(0)
        }
        sysno::CPU_ID => Ok(sched::cpu_id() as u64),
        #[cfg(any(board = "rpi4", board = "rpi_zero2w"))]
        sysno::HEADER_GRANT..=sysno::HEADER_I2C | sysno::HEADER_GENET | sysno::HEADER_SDIO => {
            header::call(i, op, a, b, c)
        }
        // PID0 may connect a live, unbound client to one live server.
        sysno::PROC_CONNECT if i == 0 && j != 0 && index(b) != 0 && j != index(b) => {
            let _guard = transaction();
            let k = index(b);
            if !live(a) || !live(b) || !leader(j) || !leader(k) || stopping(j) || stopping(k) {
                return Err(3);
            }
            r.peer
                .compare_exchange(NONE, b, AcqRel, Acquire)
                .map_err(|_| 2u64)?;
            Ok(0)
        }
        sysno::CONSOLE_NEXT | sysno::CONSOLE_REPLY => console::service(i, op, a),
        sysno::BARE_GRANT | sysno::BARE_ATTACH if console::ENABLE.load(Acquire) != 0 => Err(8),
        sysno::BARE_GRANT | sysno::BARE_ATTACH => bare_client::call(i, op, a, b),
        sysno::PEER_ALIVE => {
            let _guard = transaction();
            channel(i, a).map(|_| 0)
        }
        sysno::PEER_NOTIFY => {
            let _guard = transaction();
            let peer = channel(i, a)?;
            bpoll::notify(peer);
            Ok(0)
        }
        sysno::FD_CREATE..=sysno::FILE_READ => bpoll::call(i, op, a, b, c),
        sysno::WAIT_ANY => wait_any(i, [a, b, c, d], e),
        sysno::SHM_CREATE..=sysno::SHM_PAGES | sysno::SHM_SEND => shm::call(i, op, a, b, c),
        #[cfg(board = "qemu_virt")]
        sysno::VIRTIO_BIND..=sysno::VIRTIO_RESET => virtio::call(i, op, a, b, c),
        #[cfg(any(board = "qemu_virt", board = "rpi_zero2w"))]
        sysno::USB_BIND..=sysno::USB_ACK => usb::call(i, op, a, b, c),
        #[cfg(any(board = "qemu_virt", board = "rpi_zero2w"))]
        sysno::DRIVER_GRANT..=sysno::DMA_FREE => driver::call(i, op, a, b),
        sysno::INSPECT_SYSTEM..=sysno::INSPECT_THREAD_STATS => inspect::call(i, op, a, b, c),
        sysno::SCHED_TIMER_IRQS => Ok(TICK[sched::cpu_id()].load(Relaxed)),
        sysno::PROC_GRANT_KILL if i == 0 && j != 0 => {
            let _g = transaction();
            if !leader(j)
                || !live(a)
                || (b != NONE && (!leader(index(b)) || b == 0 || b == a || !live(b)))
            {
                return Err(3);
            }
            r.kill_right.store(b, Release);
            Ok(0)
        }
        sysno::PROC_KILL if j != 0 => {
            let _g = transaction();
            if i != 0 && me.kill_right.load(Acquire) != a {
                return Err(8);
            }
            if !leader(j) || !live(a) {
                return Err(3);
            }
            r.stop.store(1, Release);
            poke(j);
            Ok(0)
        }
        sysno::PROC_WAIT if i == 0 && j != 0 => {
            {
                let _guard = transaction();
                if !leader(j) || r.pid.load(Acquire) != a || r.state.load(Acquire) == EMPTY {
                    return Err(3);
                }
            }
            wait(i, Block::Join(j), b)?;
            let _g = transaction();
            Ok(threads::reap(j))
        }
        sysno::PROC_SIGNAL => {
            let _g = transaction();
            channel(i, a)?;
            if b == 0 {
                return Err(3);
            }
            r.signals.fetch_or(b, AcqRel);
            poke(j);
            Ok(0)
        }
        sysno::PROC_WAIT_SIGNAL if a != 0 => {
            wait(i, Block::Signal(a), b)?;
            Ok(me.signals.fetch_and(!a, AcqRel) & a)
        }
        sysno::PROC_SEND | sysno::PROC_SEND_UNTIL => {
            send(i, a, b, (op == sysno::PROC_SEND_UNTIL).then_some(c))
        }
        sysno::PROC_RECV => recv(i, a, b),
        sysno::SCHED_YIELD => {
            stats::yielded(i);
            native::yield_cpu();
            Ok(0)
        }
        sysno::SCHED_SLEEP_UNTIL => {
            while time::monotonic_ns() < a && !stopping(i) && me.cancel.load(Acquire) == 0 {
                park(Block::Sleep, a)
            }
            Ok(0)
        }
        _ => Err(8),
    }
}
#[deny(unreachable_patterns)]
pub fn syscall(regs: &mut [u64; 20], esr: u64) -> u64 {
    let i = current();
    if stopping(i) {
        return 4;
    }
    if super::DEMO.load(Acquire) == 17 && esr >> 26 != 0x15 {
        use kernel::bsp::uart;
        let far: u64;
        unsafe {
            asm!("mrs {},far_el1",out(reg)far);
        }
        uart::puts("dyn: fault EC=");
        uart::put_u64_decimal(esr >> 26);
        uart::puts(" ISS=");
        uart::put_u64_decimal(esr & 127);
        uart::puts(" FAR=");
        uart::put_u64_decimal(far);
        uart::puts("\n");
    }
    if esr >> 26 != 0x15 || esr & 0xffff != native::GATE {
        return 3;
    }
    match regs[8] {
        sysno::EXIT => {
            DIR[i].result.store(regs[0] & 0xffff_ffff, Release);
            return 1;
        }
        sysno::WRITE => {
            let _g = transaction();
            regs[0] = el0::job_write(group(i), regs[0], regs[1])
        }
        op => {
            let result = invoke(i, op, regs[0], regs[1], regs[2], regs[3], regs[4]);
            (regs[0], regs[1]) = result.map_or_else(|e| (0, e), |v| (v, 0));
        }
    }
    if stopping(i) { 4 } else { 0 }
}
pub(super) fn contexts() -> u64 {
    DIR.iter()
        .filter(|r| r.state.load(Acquire) != EMPTY)
        .count() as u64
}
