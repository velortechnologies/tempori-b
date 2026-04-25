#![allow(unsafe_op_in_unsafe_fn)]
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_ptr_alignment,
    clippy::needless_range_loop,
    clippy::ptr_as_ptr
)]

//! Stage-0 kernel threading: single CPU, EL1 only, timer preemption, plain round-robin.
//! `weight` in [`Thread`] is reserved for future weighted RR — not used for policy yet.
//!
//! Invariants (meeting `threading`): kernel-only threads, no FP/SIMD save, preempt only via arch
//! timer PPI 30, one saved-context shape (`El1IrqFrame`).

use core::cell::UnsafeCell;
use core::mem::size_of;
use core::ptr::{addr_of_mut, null_mut, read_volatile, write_bytes, write_volatile};
use core::sync::atomic::{Ordering, fence};

use core::arch::asm;

use crate::El1IrqFrame;
use crate::arch_timer;
use crate::hard_realtime;
use crate::logging;
use crate::time;
use kernel::BootMode;
use kernel::bsp::{sched_resolved_ttbr0, uart};
use kernel::ipc::{self, IpcError, Message, TaskId};

/// Exported for `switch.s` — layout must match assembly loads at offsets 0, 8, 16.
#[repr(C)]
pub struct SchedIrqSwitch {
    pub old_saved_sp: *mut u64,
    pub new_sp: u64,
    /// Physical L1 for `TTBR0_EL1` when switching; `0` in [`Thread::ttbr0_root`] is resolved in [`try_request_switch`].
    pub new_ttbr0: u64,
    pub do_switch: u64,
}

#[unsafe(no_mangle)]
pub static mut sched_irq_switch: SchedIrqSwitch = SchedIrqSwitch {
    old_saved_sp: null_mut(),
    new_sp: 0,
    new_ttbr0: 0,
    do_switch: 0,
};

pub const MAX_THREADS: usize = 4;
const _: () = assert!(MAX_THREADS == 4);
const _: () = assert!((8192 - size_of::<El1IrqFrame>()).is_multiple_of(16));

/// Idle thread is always runnable but must lose every EDF tie against workers.
const EDF_DEADLINE_IDLE: u64 = u64::MAX;

#[inline]
fn use_edf_sched() -> bool {
    cfg!(board = "rpi5") && kernel::pi_rt_measurement_boot(kernel::kernel_boot_mode())
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum ThreadState {
    Runnable,
    Sleeping,
}

#[derive(Clone, Copy)]
pub struct Thread {
    saved_sp: u64,
    state: ThreadState,
    /// Wake time in [`time::monotonic_ns`] when [`ThreadState::Sleeping`]; ignored if runnable.
    wake_at: u64,
    /// Earliest-deadline key for runnable threads (Pi RT measurement modes); [`EDF_DEADLINE_IDLE`] for idle.
    edf_deadline_ns: u64,
    /// Reserved for future weighted timeslicing — v0 scheduler ignores this field.
    #[allow(dead_code)]
    weight: u8,
    /// `0` → default kernel L1; else physical root for `TTBR0` (`mmu-b` on QEMU `virt` only).
    pub(crate) ttbr0_root: u64,
}

impl Thread {
    const fn new(weight: u8) -> Self {
        Self {
            saved_sp: 0,
            state: ThreadState::Runnable,
            wake_at: 0,
            edf_deadline_ns: 0,
            weight,
            ttbr0_root: 0,
        }
    }

    fn is_runnable(&self) -> bool {
        self.state == ThreadState::Runnable
    }
}

static mut THREADS: [Thread; MAX_THREADS] = [
    Thread::new(0),
    Thread::new(1),
    Thread::new(2),
    Thread::new(3),
];

static mut CURRENT: usize = 0;

/// Logical timer ticks seen by [`on_timer_tick_with_now`] (PPI IRQ path + idle `svc #2` poll). Used for `mode=test-timer` dots from non-IRQ context.
///
/// Pi 5 lab (`ipc-pi5`): `AtomicU64::fetch_add` lowers to `ldaxr`/`stlxr`; firmware left our `.bss`
/// such that those exclusives took **EC 0x25** (data abort) at the `ldaxr`. The Omnissiah demands
/// plain `ldr`/`str` here — stage-0 is single-core; IRQ and SVC tick paths do not interleave this counter.
struct VolatileTickCounter(UnsafeCell<u64>);

unsafe impl Sync for VolatileTickCounter {}

impl VolatileTickCounter {
    const fn new() -> Self {
        Self(UnsafeCell::new(0))
    }

    fn ptr(&self) -> *mut u64 {
        self.0.get()
    }
}

static TIMER_TICKS: VolatileTickCounter = VolatileTickCounter::new();

pub fn timer_tick_count() -> u64 {
    unsafe { read_volatile(TIMER_TICKS.ptr()) }
}

/// Earliest `wake_at` among sleeping threads (`None` if no finite sleepers).
#[must_use]
/// RT-3: measurement thread is in `svc #1` sleep (caller must already be in `mode=test-irq-latency`).
#[inline]
pub fn irq_latency_thread1_sleeping() -> bool {
    unsafe { THREADS[1].state == ThreadState::Sleeping }
}

#[inline]
pub fn irq_latency_thread1_wake_at() -> u64 {
    unsafe { THREADS[1].wake_at }
}

pub fn earliest_sleep_deadline_ns() -> Option<u64> {
    unsafe {
        let mut best: Option<u64> = None;
        for i in 0..MAX_THREADS {
            let t = &raw mut THREADS[i];
            if (*t).state != ThreadState::Sleeping {
                continue;
            }
            let w = (*t).wake_at;
            if w == u64::MAX {
                continue;
            }
            best = Some(match best {
                None => w,
                Some(b) => b.min(w),
            });
        }
        best
    }
}

/// Enable or park yield-storm helper threads (2 and 3) for hard-realtime harness phases.
///
/// # Safety
/// Call from the benchmark driver (thread 1) between phases, not while threads 2/3 are executing
/// this driver's stack assumptions — stage-0 is cooperative enough if the driver runs alone after
/// parking (idle phase: storm threads are parked before they were ever run).
pub unsafe fn rt_set_yield_storm_active(active: bool) {
    if active {
        THREADS[2].state = ThreadState::Runnable;
        THREADS[2].edf_deadline_ns = 0;
        THREADS[3].state = ThreadState::Runnable;
        THREADS[3].edf_deadline_ns = 0;
    } else {
        THREADS[2].state = ThreadState::Sleeping;
        THREADS[2].wake_at = u64::MAX;
        THREADS[3].state = ThreadState::Sleeping;
        THREADS[3].wake_at = u64::MAX;
    }
    arch_timer::rearm();
}

#[repr(C, align(16))]
struct Stack8k([u8; 8192]);

static mut STACK_A: Stack8k = Stack8k([0; 8192]);
static mut STACK_B: Stack8k = Stack8k([0; 8192]);
static mut STACK_C: Stack8k = Stack8k([0; 8192]);

/// # Safety
/// `entry` must be a valid `extern "C" fn() -> !` for this EL/stack.
unsafe fn push_synthetic_frame(stack_base: *const u8, stack_size: usize, entry: usize) -> u64 {
    let top = stack_base as usize + stack_size;
    let frame_base = top - size_of::<El1IrqFrame>();
    let p = frame_base as *mut u8;
    write_bytes(p, 0, size_of::<El1IrqFrame>());
    let f = p.cast::<El1IrqFrame>();
    (*f).elr_el1 = entry as u64;
    /* EL1h AArch64: M[4:0]=0b00101. */
    (*f).spsr_el1 = 0x0000_0005;
    frame_base as u64
}

pub unsafe fn init(boot_mode: BootMode) {
    ipc::reset_broker_for_boot();
    THREADS[0] = Thread::new(0);
    if boot_mode == BootMode::TestScheduler {
        let stack_a = addr_of_mut!(STACK_A) as *const u8;
        let stack_b = addr_of_mut!(STACK_B) as *const u8;
        let stack_c = addr_of_mut!(STACK_C) as *const u8;
        let ep_a = thread_a_main as usize;
        let ep_b = thread_b_main as usize;
        let ep_t = thread_time_main as usize;
        THREADS[1].saved_sp = push_synthetic_frame(stack_a, size_of::<Stack8k>(), ep_a);
        THREADS[2].saved_sp = push_synthetic_frame(stack_b, size_of::<Stack8k>(), ep_b);
        THREADS[3].saved_sp = push_synthetic_frame(stack_c, size_of::<Stack8k>(), ep_t);
        THREADS[1].state = ThreadState::Runnable;
        THREADS[2].state = ThreadState::Runnable;
        THREADS[3].state = ThreadState::Runnable;
    } else if boot_mode == BootMode::TestMmuB {
        #[cfg(all(target_os = "none", not(test), board = "qemu_virt"))]
        {
            use kernel::bsp::aspace::{Aspace, USER_GIB4_BASE};

            const PA_A: u64 = 0x40a0_0000;
            const PA_B: u64 = 0x40a0_1000;
            // SAFETY: raw RAM in the audited identity map; before `Aspace` maps these phys pages.
            unsafe {
                (PA_A as *mut u64).write_volatile(10_001);
                (PA_B as *mut u64).write_volatile(20_002);
            }
            // SAFETY: one-time boot; `init_identity_el1` already installed the default L1.
            let (root_a, root_b) = unsafe {
                let a = Aspace::new_with_user_page(USER_GIB4_BASE, PA_A, true)
                    .expect("mmu-b: aspace A");
                let b = Aspace::new_with_user_page(USER_GIB4_BASE, PA_B, true)
                    .expect("mmu-b: aspace B");
                (a.root_phys(), b.root_phys())
            };
            let stack_a = addr_of_mut!(STACK_A) as *const u8;
            let stack_b = addr_of_mut!(STACK_B) as *const u8;
            let ep1 = mmu_b_thread1_main as usize;
            let ep2 = mmu_b_thread2_main as usize;
            THREADS[1].saved_sp = push_synthetic_frame(stack_a, size_of::<Stack8k>(), ep1);
            THREADS[2].saved_sp = push_synthetic_frame(stack_b, size_of::<Stack8k>(), ep2);
            THREADS[1].state = ThreadState::Runnable;
            THREADS[2].state = ThreadState::Runnable;
            THREADS[1].ttbr0_root = root_a;
            THREADS[2].ttbr0_root = root_b;
            THREADS[3].state = ThreadState::Sleeping;
            THREADS[3].wake_at = u64::MAX;
        }
        #[cfg(not(all(target_os = "none", not(test), board = "qemu_virt")))]
        {
            for i in 1..MAX_THREADS {
                THREADS[i] = Thread::new(i as u8);
                THREADS[i].saved_sp = 0;
                THREADS[i].state = ThreadState::Sleeping;
                THREADS[i].wake_at = u64::MAX;
            }
        }
    } else if boot_mode == BootMode::TestIpc {
        let stack_a = addr_of_mut!(STACK_A) as *const u8;
        let stack_b = addr_of_mut!(STACK_B) as *const u8;
        let ep_a = thread_ipc_a_main as usize;
        let ep_b = thread_ipc_b_main as usize;
        THREADS[1].saved_sp = push_synthetic_frame(stack_a, size_of::<Stack8k>(), ep_a);
        THREADS[2].saved_sp = push_synthetic_frame(stack_b, size_of::<Stack8k>(), ep_b);
        THREADS[1].state = ThreadState::Runnable;
        THREADS[2].state = ThreadState::Runnable;
        THREADS[3].saved_sp = 0;
        THREADS[3].state = ThreadState::Sleeping;
        THREADS[3].wake_at = u64::MAX;
    } else if matches!(
        boot_mode,
        BootMode::TestHardRealtimeSmoke | BootMode::TestHardRealtime
    ) {
        let stack_a = addr_of_mut!(STACK_A) as *const u8;
        let stack_b = addr_of_mut!(STACK_B) as *const u8;
        let stack_c = addr_of_mut!(STACK_C) as *const u8;
        let ep_rt = hard_realtime::thread_rt_main as usize;
        let ep_storm = hard_realtime::thread_yield_storm as usize;
        THREADS[1].saved_sp = push_synthetic_frame(stack_a, size_of::<Stack8k>(), ep_rt);
        THREADS[2].saved_sp = push_synthetic_frame(stack_b, size_of::<Stack8k>(), ep_storm);
        THREADS[3].saved_sp = push_synthetic_frame(stack_c, size_of::<Stack8k>(), ep_storm);
        THREADS[1].state = ThreadState::Runnable;
        THREADS[2].state = ThreadState::Sleeping;
        THREADS[2].wake_at = u64::MAX;
        THREADS[3].state = ThreadState::Sleeping;
        THREADS[3].wake_at = u64::MAX;
    } else if boot_mode == BootMode::TestHardRealtimeIpc {
        let stack_a = addr_of_mut!(STACK_A) as *const u8;
        let stack_b = addr_of_mut!(STACK_B) as *const u8;
        let ep_a = hard_realtime::thread_rt_ipc_a_main as usize;
        let ep_b = hard_realtime::thread_rt_ipc_b_main as usize;
        THREADS[1].saved_sp = push_synthetic_frame(stack_a, size_of::<Stack8k>(), ep_a);
        THREADS[2].saved_sp = push_synthetic_frame(stack_b, size_of::<Stack8k>(), ep_b);
        THREADS[1].state = ThreadState::Runnable;
        THREADS[2].state = ThreadState::Runnable;
        THREADS[3].saved_sp = 0;
        THREADS[3].state = ThreadState::Sleeping;
        THREADS[3].wake_at = u64::MAX;
    } else if boot_mode == BootMode::TestIrqLatency {
        let stack_a = addr_of_mut!(STACK_A) as *const u8;
        let ep = crate::irq_latency::thread_irq_latency_main as usize;
        THREADS[1].saved_sp = push_synthetic_frame(stack_a, size_of::<Stack8k>(), ep);
        THREADS[1].state = ThreadState::Runnable;
        THREADS[2].saved_sp = 0;
        THREADS[2].state = ThreadState::Sleeping;
        THREADS[2].wake_at = u64::MAX;
        THREADS[3].saved_sp = 0;
        THREADS[3].state = ThreadState::Sleeping;
        THREADS[3].wake_at = u64::MAX;
    } else {
        for i in 1..MAX_THREADS {
            THREADS[i] = Thread::new(i as u8);
            THREADS[i].saved_sp = 0;
            THREADS[i].state = ThreadState::Sleeping;
            THREADS[i].wake_at = u64::MAX;
        }
    }
    THREADS[0].edf_deadline_ns = EDF_DEADLINE_IDLE;
    CURRENT = 0;
}

pub(crate) unsafe fn clear_irq_switch_request() {
    sched_irq_switch.do_switch = 0;
    sched_irq_switch.old_saved_sp = null_mut();
    sched_irq_switch.new_sp = 0;
    sched_irq_switch.new_ttbr0 = 0;
}

/// Returns `false` when the target has no saved context yet (`saved_sp == 0`).
unsafe fn try_request_switch(from: usize, to: usize) -> bool {
    let old = addr_of_mut!(THREADS[from].saved_sp);
    let new_sp = THREADS[to].saved_sp;
    if new_sp == 0 {
        return false;
    }
    sched_irq_switch.old_saved_sp = old;
    sched_irq_switch.new_sp = new_sp;
    sched_irq_switch.new_ttbr0 = sched_resolved_ttbr0(unsafe { THREADS[to].ttbr0_root });
    sched_irq_switch.do_switch = 1;
    /* `irq_dispatch_asm_tail` loads `sched_irq_switch` with plain `ldr` — publish before return. */
    fence(Ordering::SeqCst);
    true
}

unsafe fn wake_sleepers(now: u64) -> Option<usize> {
    let mut first_woken = None;
    for i in 0..MAX_THREADS {
        let t = &raw mut THREADS[i];
        if (*t).state == ThreadState::Sleeping && now >= (*t).wake_at {
            (*t).state = ThreadState::Runnable;
            (*t).edf_deadline_ns = (*t).wake_at;
            if first_woken.is_none() {
                first_woken = Some(i);
            }
        }
    }
    first_woken
}

unsafe fn best_runnable_edf() -> Option<usize> {
    let mut best: Option<usize> = None;
    for j in 0..MAX_THREADS {
        if !THREADS[j].is_runnable() {
            continue;
        }
        best = Some(match best {
            None => j,
            Some(b) => {
                let dj = THREADS[j].edf_deadline_ns;
                let db = THREADS[b].edf_deadline_ns;
                if (dj, j) < (db, b) { j } else { b }
            }
        });
    }
    best
}

unsafe fn pick_next_edf_excluding(from: usize) -> Option<usize> {
    let mut best: Option<usize> = None;
    for j in 0..MAX_THREADS {
        if j == from || !THREADS[j].is_runnable() {
            continue;
        }
        best = Some(match best {
            None => j,
            Some(b) => {
                let dj = THREADS[j].edf_deadline_ns;
                let db = THREADS[b].edf_deadline_ns;
                if (dj, j) < (db, b) { j } else { b }
            }
        });
    }
    best
}

unsafe fn pick_next_runnable(from: usize) -> usize {
    for step in 1..=MAX_THREADS {
        let j = (from + step) % MAX_THREADS;
        if THREADS[j].is_runnable() {
            return j;
        }
    }
    from
}

/// Timer tick: rearm + wake sleepers + maybe preempt (round-robin). `now` must match any RT-3 gate in the caller.
pub unsafe fn on_timer_tick_with_now(now: u64) {
    let p = TIMER_TICKS.ptr();
    let v = read_volatile(p);
    write_volatile(p, v.wrapping_add(1));
    clear_irq_switch_request();
    let woken = wake_sleepers(now);
    let cur = CURRENT;
    // EDF: refresh the running thread's deadline key each tick so a stale `edf_deadline_ns` cannot
    // block preemption after wake (idle thread 0 keeps `EDF_DEADLINE_IDLE` — never overwrite).
    if use_edf_sched() && cur != 0 {
        THREADS[cur].edf_deadline_ns = now;
    }
    let next = if use_edf_sched() {
        let _ = woken;
        best_runnable_edf().unwrap_or(cur)
    } else {
        woken.unwrap_or_else(|| pick_next_runnable(cur))
    };
    if next != cur {
        let ok = try_request_switch(cur, next);
        if ok {
            CURRENT = next;
        }
    }
}

unsafe fn pick_next_for_syscall(from: usize) -> usize {
    pick_next_runnable(from)
}

/// Voluntary yield: runnable, switch to another runnable if any.
pub unsafe fn yield_current(_frame: *mut El1IrqFrame) {
    clear_irq_switch_request();
    let cur = CURRENT;
    if use_edf_sched() {
        THREADS[cur].edf_deadline_ns = time::monotonic_ns();
    }
    let next = if use_edf_sched() {
        pick_next_edf_excluding(cur).unwrap_or(cur)
    } else {
        pick_next_for_syscall(cur)
    };
    if next != cur && try_request_switch(cur, next) {
        CURRENT = next;
    }
}

/// Sleep until `deadline` (monotonic ns); thread sleeps, another runnable runs.
pub unsafe fn sleep_until_current(_frame: *mut El1IrqFrame, deadline: u64) {
    clear_irq_switch_request();
    let cur = CURRENT;
    /* Pick while `cur` is still runnable — otherwise [`pick_next_runnable`] skips `cur` and may return `cur` when only the idle slot is runnable, making `svc #1` a no-op spin. */
    let next = if use_edf_sched() {
        pick_next_edf_excluding(cur).unwrap_or(cur)
    } else {
        pick_next_for_syscall(cur)
    };
    if next == cur {
        arch_timer::rearm();
        return;
    }
    THREADS[cur].state = ThreadState::Sleeping;
    THREADS[cur].wake_at = deadline;
    if !try_request_switch(cur, next) {
        THREADS[cur].state = ThreadState::Runnable;
        arch_timer::rearm();
        return;
    }
    CURRENT = next;
    arch_timer::rearm();
}

#[unsafe(no_mangle)]
pub extern "C" fn thread_a_main() -> ! {
    loop {
        uart::puts("A\n");
        sleep_for_ns(1_000_000_000);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn thread_b_main() -> ! {
    loop {
        uart::puts("B\n");
        sleep_for_ns(1_000_000_000);
    }
}

/// Prints `T=<ms>ms` plus a line break from [`time::monotonic_ns`] / 1_000_000 (smoke parses this line; UART emits CRLF).
#[unsafe(no_mangle)]
pub extern "C" fn thread_time_main() -> ! {
    loop {
        let ms = time::monotonic_ns() / 1_000_000;
        uart::puts("T=");
        uart::put_u64_decimal(ms);
        uart::puts("ms\n");
        sleep_for_ns(1_000_000_000);
    }
}

pub fn sleep_for_ns(ns: u64) {
    let now = time::monotonic_ns();
    let deadline = now.saturating_add(ns);
    unsafe {
        asm!("svc #1", in("x0") deadline, options(nomem));
    }
}

#[allow(dead_code)]
pub fn yield_cpu() {
    unsafe {
        asm!("svc #0", options(nomem));
    }
}

#[must_use]
pub fn ipc_current_task() -> TaskId {
    // SAFETY: `CURRENT` is always a valid thread index < `MAX_THREADS`.
    unsafe { TaskId::new(CURRENT as u16).unwrap() }
}

fn ipc_user_send(msg: &Message) -> Result<(), IpcError> {
    let mut x0 = core::ptr::from_ref(msg) as usize as u64;
    unsafe {
        /* No `nomem`: the kernel reads `*msg` — release wrongly elided stores if we lied to LLVM. */
        asm!("svc #3", inlateout("x0") x0);
    }
    IpcError::from_syscall_u64(x0)
}

fn ipc_user_recv(out: &mut Message, from: TaskId) -> Result<(), IpcError> {
    let mut x0 = core::ptr::from_mut(out) as usize as u64;
    let x1 = u64::from(from.raw());
    unsafe {
        /* No `nomem`: the kernel writes `*out` after recv. */
        asm!("svc #4", inlateout("x0") x0, in("x1") x1);
    }
    IpcError::from_syscall_u64(x0)
}

/// Log line via broker → [`ServiceId::UART_LOG`] → `async_log` (test-ipc heresy ban).
///
/// The UART service path never allocates a broker slot, so [`IpcError::SlotBusy`] cannot occur;
/// a tight retry loop remains only for hypothetical syscall edge noise.
fn ipc_uart_log_send(current: TaskId, payload: &[u8]) {
    let Ok(msg) = Message::try_build_uart_log(current, payload) else {
        return;
    };
    while ipc_user_send(&msg).is_err() {
        yield_cpu();
    }
}

/// RT-4: `mode=test-ipc` — sleep until `next_deadline`, advance by period, then send/recv (**1 s** cadence).
/// (Meeting `test-ipc`: do not conflate microsecond stamp checks with sub-second pacing unless exit criteria say so.)
const IPC_TEST_PERIOD_NS: u64 = 1_000_000_000;

fn sleep_until_absolute_ns(deadline: u64) {
    unsafe {
        asm!("svc #1", in("x0") deadline, options(nomem));
    }
}

/// Append decimal `v` into `line[p..]`; returns end index or `None` on overflow.
fn ipc_rt4_format_u64(line: &mut [u8], p: usize, v: u64) -> Option<usize> {
    let mut tmp = [0u8; 22];
    let mut i = 0usize;
    if v == 0 {
        tmp[0] = b'0';
        i = 1;
    } else {
        let mut n = v;
        while n > 0 && i < tmp.len() {
            tmp[i] = b'0' + ((n % 10) as u8);
            n /= 10;
            i += 1;
        }
    }
    let end = p.checked_add(i)?;
    if end > line.len() {
        return None;
    }
    for j in 0..i {
        line[p + j] = tmp[i - 1 - j];
    }
    Some(end)
}

fn ipc_rt4_log_line(tid: TaskId, prefix: &[u8], a: u64, sep: &[u8], b: u64) {
    let mut line = [0u8; 96];
    if prefix.len() >= line.len() {
        return;
    }
    line[..prefix.len()].copy_from_slice(prefix);
    let mut p = prefix.len();
    let Some(p2) = ipc_rt4_format_u64(&mut line, p, a) else {
        return;
    };
    p = p2;
    if p.saturating_add(sep.len()) > line.len() {
        return;
    }
    line[p..p + sep.len()].copy_from_slice(sep);
    p += sep.len();
    let Some(end) = ipc_rt4_format_u64(&mut line, p, b) else {
        return;
    };
    ipc_uart_log_send(tid, &line[..end]);
}

#[unsafe(no_mangle)]
pub extern "C" fn thread_ipc_a_main() -> ! {
    let tid_a = TaskId::new(1).unwrap();
    let tid_b = TaskId::new(2).unwrap();
    ipc_uart_log_send(tid_a, b"ipc: A start\n");
    let mut seq: u64 = 0;
    let mut next_deadline = time::monotonic_ns().saturating_add(IPC_TEST_PERIOD_NS);
    loop {
        let now = time::monotonic_ns();
        if next_deadline <= now {
            let late_ns = now.saturating_sub(next_deadline);
            if late_ns > 1_000_000 && seq.is_multiple_of(256) {
                ipc_rt4_log_line(
                    tid_a,
                    b"ipc: rt4 sched_lateness_ns=",
                    late_ns,
                    b" seq=",
                    seq,
                );
            }
            while next_deadline <= time::monotonic_ns() {
                next_deadline = next_deadline.saturating_add(IPC_TEST_PERIOD_NS);
            }
        }
        sleep_until_absolute_ns(next_deadline);
        next_deadline = next_deadline.saturating_add(IPC_TEST_PERIOD_NS);

        let msg = Message::try_build_direct(tid_a, tid_b, &seq.to_le_bytes()).unwrap();
        loop {
            match ipc_user_send(&msg) {
                Ok(()) => break,
                Err(IpcError::SlotBusy) => yield_cpu(),
                Err(_) => yield_cpu(),
            }
        }
        let mut got = Message::new_zeroed();
        loop {
            match ipc_user_recv(&mut got, tid_b) {
                Ok(()) => break,
                Err(IpcError::Empty) => yield_cpu(),
                Err(_) => yield_cpu(),
            }
        }
        let n = usize::min(got.payload_len as usize, 8);
        let mut le = [0u8; 8];
        le[..n].copy_from_slice(&got.payload[..n]);
        seq = u64::from_le_bytes(le);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn thread_ipc_b_main() -> ! {
    let tid_a = TaskId::new(1).unwrap();
    let tid_b = TaskId::new(2).unwrap();
    ipc_uart_log_send(tid_b, b"ipc: B start\n");
    let mut next_deadline = time::monotonic_ns().saturating_add(IPC_TEST_PERIOD_NS);
    let mut prev_seq: u64 = 0;
    loop {
        let now = time::monotonic_ns();
        if next_deadline <= now {
            let late_ns = now.saturating_sub(next_deadline);
            if late_ns > 1_000_000 && prev_seq.is_multiple_of(256) {
                ipc_rt4_log_line(
                    tid_b,
                    b"ipc: rt4 sched_lateness_ns=",
                    late_ns,
                    b" seq=",
                    prev_seq,
                );
            }
            while next_deadline <= time::monotonic_ns() {
                next_deadline = next_deadline.saturating_add(IPC_TEST_PERIOD_NS);
            }
        }
        sleep_until_absolute_ns(next_deadline);
        next_deadline = next_deadline.saturating_add(IPC_TEST_PERIOD_NS);

        let mut m = Message::new_zeroed();
        loop {
            match ipc_user_recv(&mut m, tid_a) {
                Ok(()) => break,
                Err(IpcError::Empty) => yield_cpu(),
                Err(_) => yield_cpu(),
            }
        }
        let t_recv = time::monotonic_ns();
        let mut route_line = [0u8; 64];
        if let Some(slice) = logging::ipc_delivered_line_buf(&m, &mut route_line) {
            ipc_uart_log_send(tid_b, slice);
        }
        let n = usize::min(m.payload_len as usize, 8);
        let mut le = [0u8; 8];
        le[..n].copy_from_slice(&m.payload[..n]);
        let v = u64::from_le_bytes(le);
        let reply = v.wrapping_add(1);
        let seq = reply;
        let t_send = time::monotonic_ns();
        let pair_adjacent_ns = t_send.saturating_sub(t_recv);
        if seq.is_multiple_of(512) {
            ipc_rt4_log_line(
                tid_b,
                b"ipc: rt4 pair_adjacent_ns=",
                pair_adjacent_ns,
                b" seq=",
                seq,
            );
        }
        if pair_adjacent_ns > 20_000 && seq.is_multiple_of(128) {
            ipc_rt4_log_line(
                tid_b,
                b"ipc: rt4 WARN stamp_pair_gt_20us_ns=",
                pair_adjacent_ns,
                b" seq=",
                seq,
            );
        }
        let out = Message::try_build_direct(tid_b, tid_a, &reply.to_le_bytes()).unwrap();
        if let Some(slice) = logging::ipc_delivered_line_buf(&out, &mut route_line) {
            ipc_uart_log_send(tid_b, slice);
        }
        loop {
            match ipc_user_send(&out) {
                Ok(()) => break,
                Err(IpcError::SlotBusy) => yield_cpu(),
                Err(_) => yield_cpu(),
            }
        }
        prev_seq = seq;
    }
}

const MMU_B_USER_U64_VA: u64 = 0x1_0000_0000;

/// `mode=test-mmu-b` — read distinct mapped u64 at `0x1_0000_0000` (see `aspace` / `docs/stage-1b-aspace.md`).
#[unsafe(no_mangle)]
pub extern "C" fn mmu_b_thread1_main() -> ! {
    loop {
        let v = unsafe { core::ptr::read_volatile(MMU_B_USER_U64_VA as *const u64) };
        uart::puts("mmu-b: t1 uqword=");
        uart::put_u64_decimal(v);
        uart::puts("\n");
        sleep_for_ns(1_000_000_000);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn mmu_b_thread2_main() -> ! {
    loop {
        let v = unsafe { core::ptr::read_volatile(MMU_B_USER_U64_VA as *const u64) };
        uart::puts("mmu-b: t2 uqword=");
        uart::put_u64_decimal(v);
        uart::puts("\n");
        sleep_for_ns(1_000_000_000);
    }
}
