#![allow(unsafe_op_in_unsafe_fn)]
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_ptr_alignment,
    clippy::needless_range_loop,
    clippy::ptr_as_ptr
)]

//! Stage-0 kernel threading: CPU-local, EL1 only, timer preemption, plain round-robin.
//! `weight` in [`Thread`] is reserved for future weighted RR — not used for policy yet.
//!
//! Invariants (meeting `threading`): kernel-only threads, no FP/SIMD save, preempt only via arch
//! timer PPI 30, one saved-context shape (`El1IrqFrame`).

use core::mem::size_of;
use core::ptr::{addr_of_mut, null_mut, read_volatile, write_bytes, write_volatile};
use core::sync::atomic::{Ordering, fence};

use crate::native::{ipc_user_recv, ipc_user_send};

use crate::El1IrqFrame;
use crate::arch_timer;
#[cfg(feature = "rt-bench")]
use crate::hard_realtime;
use crate::logging;
use crate::time;
use kernel::BootMode;
use kernel::bsp::{sched_resolved_ttbr0, uart};
use kernel::edf::{self, Event};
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

pub const MAX_THREADS: usize = 4;
const _: () = assert!(MAX_THREADS == ipc::IPC_MAX_TASKS);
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
    #[cfg(all(
        any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
        feature = "smp"
    ))]
    MailWait(Option<TaskId>),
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

// The first two fields form the ABI with switch.s and vectors.s.
// Only this PE accesses its record, with IRQs masked during mutation.
#[repr(C, align(128))]
struct CpuLocal {
    switch: SchedIrqSwitch,
    irq_top: usize,
    id: usize,
    current: usize,
    ticks: u64,
    interrupts: u64,
    threads: [Thread; MAX_THREADS],
}
const _: () = assert!(core::mem::offset_of!(CpuLocal, irq_top) == 32);
const _: () = assert!(core::mem::offset_of!(SchedIrqSwitch, do_switch) == 24);

const NCPU: usize = if cfg!(all(
    any(
        any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
        board = "odroid_n2"
    ),
    feature = "smp"
)) {
    kernel::topology::MAX_CPUS
} else {
    1
};
static mut CPUS: [CpuLocal; NCPU] = [const {
    CpuLocal {
        switch: SchedIrqSwitch {
            old_saved_sp: null_mut(),
            new_sp: 0,
            new_ttbr0: 0,
            do_switch: 0,
        },
        irq_top: 0,
        id: 0,
        current: 0,
        ticks: 0,
        interrupts: 0,
        threads: [Thread::new(0); MAX_THREADS],
    }
}; NCPU];

/// Called exactly once per PE before installing the normal exception vectors.
pub unsafe fn bind(id: usize, irq_top: usize) {
    let cpu = addr_of_mut!(CPUS[id]);
    (*cpu).id = id;
    (*cpu).irq_top = irq_top;
    core::arch::asm!("msr tpidr_el1, {}","isb",in(reg)cpu,options(nostack));
}
#[inline(always)]
fn local() -> *mut CpuLocal {
    let p: *mut CpuLocal;
    unsafe {
        core::arch::asm!("mrs {}, tpidr_el1",out(reg)p,options(nostack,nomem));
    }
    p
}
pub fn cpu_id() -> usize {
    unsafe { (*local()).id }
}
pub fn interrupt_counter() -> *mut u64 {
    unsafe { addr_of_mut!((*local()).interrupts) }
}

pub fn timer_tick_count() -> u64 {
    unsafe { read_volatile(addr_of_mut!((*local()).ticks)) }
}

/// Earliest `wake_at` among sleeping threads (`None` if no finite sleepers).
#[must_use]
/// RT-3: measurement thread is in `svc #26, x8=1` sleep (caller must already be in `mode=test-irq-latency`).
#[inline]
pub fn irq_latency_thread1_sleeping() -> bool {
    unsafe { (*local()).threads[1].state == ThreadState::Sleeping }
}

#[inline]
pub fn irq_latency_thread1_wake_at() -> u64 {
    unsafe { (*local()).threads[1].wake_at }
}

// Called with local exceptions masked. Idle must not compete with workers.
pub fn needs_quantum() -> bool {
    unsafe {
        let cpu = local();
        let n = (1..MAX_THREADS)
            .filter(|&i| (*cpu).threads[i].is_runnable())
            .count();
        n > 1 || (n == 1 && (*cpu).current == 0)
    }
}

pub fn earliest_sleep_deadline_ns() -> Option<u64> {
    unsafe {
        let mut best: Option<u64> = None;
        for i in 0..MAX_THREADS {
            let t = &raw mut (*local()).threads[i];
            if (*t).state == ThreadState::Runnable {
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
#[cfg(feature = "rt-bench")]
pub unsafe fn rt_set_yield_storm_active(active: bool) {
    if active {
        (*local()).threads[2].state = ThreadState::Runnable;
        (*local()).threads[2].edf_deadline_ns = 0;
        (*local()).threads[3].state = ThreadState::Runnable;
        (*local()).threads[3].edf_deadline_ns = 0;
    } else {
        (*local()).threads[2].state = ThreadState::Sleeping;
        (*local()).threads[2].wake_at = u64::MAX;
        (*local()).threads[3].state = ThreadState::Sleeping;
        (*local()).threads[3].wake_at = u64::MAX;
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

#[cfg(all(
    any(
        any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
        board = "odroid_n2"
    ),
    feature = "smp"
))]
pub unsafe fn init_idle() {
    let cpu = local();
    (*cpu).threads[0].edf_deadline_ns = EDF_DEADLINE_IDLE;
    for i in 1..MAX_THREADS {
        (*cpu).threads[i].state = ThreadState::Sleeping;
        (*cpu).threads[i].wake_at = u64::MAX;
    }
}

pub unsafe fn init(boot_mode: BootMode) {
    ipc::reset_broker_for_boot();
    (*local()).threads[0] = Thread::new(0);
    if boot_mode == BootMode::TestScheduler {
        let stack_a = addr_of_mut!(STACK_A) as *const u8;
        let stack_b = addr_of_mut!(STACK_B) as *const u8;
        let stack_c = addr_of_mut!(STACK_C) as *const u8;
        let ep_a = thread_a_main as *const () as usize;
        let ep_b = thread_b_main as *const () as usize;
        let ep_t = thread_time_main as *const () as usize;
        (*local()).threads[1].saved_sp = push_synthetic_frame(stack_a, size_of::<Stack8k>(), ep_a);
        (*local()).threads[2].saved_sp = push_synthetic_frame(stack_b, size_of::<Stack8k>(), ep_b);
        (*local()).threads[3].saved_sp = push_synthetic_frame(stack_c, size_of::<Stack8k>(), ep_t);
        (*local()).threads[1].state = ThreadState::Runnable;
        (*local()).threads[2].state = ThreadState::Runnable;
        (*local()).threads[3].state = ThreadState::Runnable;
    } else if boot_mode == BootMode::TestMmuB {
        #[cfg(all(
            target_os = "none",
            not(test),
            any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w")
        ))]
        {
            use kernel::bsp::aspace::{Aspace, USER_GIB4_BASE};

            const PA_A: u64 = kernel::phys::BASE as u64 + 0xa0_0000;
            const PA_B: u64 = kernel::phys::BASE as u64 + 0xa0_1000;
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
            let ep1 = mmu_b_thread1_main as *const () as usize;
            let ep2 = mmu_b_thread2_main as *const () as usize;
            (*local()).threads[1].saved_sp =
                push_synthetic_frame(stack_a, size_of::<Stack8k>(), ep1);
            (*local()).threads[2].saved_sp =
                push_synthetic_frame(stack_b, size_of::<Stack8k>(), ep2);
            (*local()).threads[1].state = ThreadState::Runnable;
            (*local()).threads[2].state = ThreadState::Runnable;
            (*local()).threads[1].ttbr0_root = root_a;
            (*local()).threads[2].ttbr0_root = root_b;
            (*local()).threads[3].state = ThreadState::Sleeping;
            (*local()).threads[3].wake_at = u64::MAX;
        }
        #[cfg(not(all(
            target_os = "none",
            not(test),
            any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w")
        )))]
        {
            for i in 1..MAX_THREADS {
                (*local()).threads[i] = Thread::new(i as u8);
                (*local()).threads[i].saved_sp = 0;
                (*local()).threads[i].state = ThreadState::Sleeping;
                (*local()).threads[i].wake_at = u64::MAX;
            }
        }
    } else if boot_mode == BootMode::TestIpc {
        let stack_a = addr_of_mut!(STACK_A) as *const u8;
        let stack_b = addr_of_mut!(STACK_B) as *const u8;
        let ep_a = thread_ipc_a_main as *const () as usize;
        let ep_b = thread_ipc_b_main as *const () as usize;
        (*local()).threads[1].saved_sp = push_synthetic_frame(stack_a, size_of::<Stack8k>(), ep_a);
        (*local()).threads[2].saved_sp = push_synthetic_frame(stack_b, size_of::<Stack8k>(), ep_b);
        (*local()).threads[1].state = ThreadState::Runnable;
        (*local()).threads[2].state = ThreadState::Runnable;
        (*local()).threads[3].saved_sp = 0;
        (*local()).threads[3].state = ThreadState::Sleeping;
        (*local()).threads[3].wake_at = u64::MAX;
    } else if matches!(
        boot_mode,
        BootMode::TestHardRealtimeSmoke
            | BootMode::TestHardRealtime
            | BootMode::TestHardRealtimeIpc
    ) {
        #[cfg(not(feature = "rt-bench"))]
        panic!("test-hard-realtime modes require --features rt-bench");
        #[cfg(feature = "rt-bench")]
        if boot_mode != BootMode::TestHardRealtimeIpc {
            let stack_a = addr_of_mut!(STACK_A) as *const u8;
            let stack_b = addr_of_mut!(STACK_B) as *const u8;
            let stack_c = addr_of_mut!(STACK_C) as *const u8;
            let ep_rt = hard_realtime::thread_rt_main as *const () as usize;
            let ep_storm = hard_realtime::thread_yield_storm as *const () as usize;
            (*local()).threads[1].saved_sp =
                push_synthetic_frame(stack_a, size_of::<Stack8k>(), ep_rt);
            (*local()).threads[2].saved_sp =
                push_synthetic_frame(stack_b, size_of::<Stack8k>(), ep_storm);
            (*local()).threads[3].saved_sp =
                push_synthetic_frame(stack_c, size_of::<Stack8k>(), ep_storm);
            (*local()).threads[1].state = ThreadState::Runnable;
            (*local()).threads[2].state = ThreadState::Sleeping;
            (*local()).threads[2].wake_at = u64::MAX;
            (*local()).threads[3].state = ThreadState::Sleeping;
            (*local()).threads[3].wake_at = u64::MAX;
        } else {
            let stack_a = addr_of_mut!(STACK_A) as *const u8;
            let stack_b = addr_of_mut!(STACK_B) as *const u8;
            let ep_a = hard_realtime::thread_rt_ipc_a_main as *const () as usize;
            let ep_b = hard_realtime::thread_rt_ipc_b_main as *const () as usize;
            (*local()).threads[1].saved_sp =
                push_synthetic_frame(stack_a, size_of::<Stack8k>(), ep_a);
            (*local()).threads[2].saved_sp =
                push_synthetic_frame(stack_b, size_of::<Stack8k>(), ep_b);
            (*local()).threads[1].state = ThreadState::Runnable;
            (*local()).threads[2].state = ThreadState::Runnable;
            (*local()).threads[3].saved_sp = 0;
            (*local()).threads[3].state = ThreadState::Sleeping;
            (*local()).threads[3].wake_at = u64::MAX;
        }
    } else if boot_mode == BootMode::TestIrqLatency {
        let stack_a = addr_of_mut!(STACK_A) as *const u8;
        let ep = crate::irq_latency::thread_irq_latency_main as *const () as usize;
        (*local()).threads[1].saved_sp = push_synthetic_frame(stack_a, size_of::<Stack8k>(), ep);
        (*local()).threads[1].state = ThreadState::Runnable;
        (*local()).threads[2].saved_sp = 0;
        (*local()).threads[2].state = ThreadState::Sleeping;
        (*local()).threads[2].wake_at = u64::MAX;
        (*local()).threads[3].saved_sp = 0;
        (*local()).threads[3].state = ThreadState::Sleeping;
        (*local()).threads[3].wake_at = u64::MAX;
    } else {
        for i in 1..MAX_THREADS {
            (*local()).threads[i] = Thread::new(i as u8);
            (*local()).threads[i].saved_sp = 0;
            (*local()).threads[i].state = ThreadState::Sleeping;
            (*local()).threads[i].wake_at = u64::MAX;
        }
    }
    (*local()).threads[0].edf_deadline_ns = EDF_DEADLINE_IDLE;
    (*local()).current = 0;
}

pub(crate) unsafe fn clear_irq_switch_request() {
    (*local()).switch.do_switch = 0;
    (*local()).switch.old_saved_sp = null_mut();
    (*local()).switch.new_sp = 0;
    (*local()).switch.new_ttbr0 = 0;
}

/// Returns `false` when the target has no saved context yet (`saved_sp == 0`).
unsafe fn try_request_switch(from: usize, to: usize) -> bool {
    let old = addr_of_mut!((*local()).threads[from].saved_sp);
    let new_sp = (*local()).threads[to].saved_sp;
    if new_sp == 0 {
        return false;
    }
    (*local()).switch.old_saved_sp = old;
    (*local()).switch.new_sp = new_sp;
    (*local()).switch.new_ttbr0 =
        sched_resolved_ttbr0(unsafe { (*local()).threads[to].ttbr0_root });
    (*local()).switch.do_switch = 1;
    /* `irq_dispatch_asm_tail` loads `sched_irq_switch` with plain `ldr` — publish before return. */
    fence(Ordering::SeqCst);
    true
}

unsafe fn wake_sleepers(now: u64) -> Option<usize> {
    let mut first_woken = None;
    for i in 0..MAX_THREADS {
        let t = &raw mut (*local()).threads[i];
        if (*t).state != ThreadState::Runnable && now >= (*t).wake_at {
            (*t).state = ThreadState::Runnable;
            (*t).edf_deadline_ns = (*t).wake_at;
            if first_woken.is_none() {
                first_woken = Some(i);
            }
        }
    }
    first_woken
}

unsafe fn pick_edf(event: Event) -> Option<usize> {
    edf::select(MAX_THREADS, event, |i| {
        let t = &*(&raw const (*local()).threads[i]);
        t.is_runnable().then_some(t.edf_deadline_ns)
    })
}

unsafe fn pick_next_runnable(from: usize) -> usize {
    pick_excluding(from, false)
}
unsafe fn pick_excluding(from: usize, sleeping: bool) -> usize {
    // On secondary PEs idle is a fallback, not a time slice.
    if cpu_id() != 0 {
        #[cfg(all(
            any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
            feature = "smp"
        ))]
        let levels = crate::primary::priorities(cpu_id());
        #[cfg(not(all(
            any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
            feature = "smp"
        )))]
        let levels = [0u8; MAX_THREADS];
        let mut best = 0;
        for step in 1..=MAX_THREADS {
            let j = (from + step) % MAX_THREADS;
            if j != 0
                && !(sleeping && j == from)
                && (*local()).threads[j].is_runnable()
                && (best == 0 || levels[j] > levels[best])
            {
                best = j
            }
        }
        return best;
    }
    for step in 1..=MAX_THREADS {
        let j = (from + step) % MAX_THREADS;
        if (*local()).threads[j].is_runnable() {
            return j;
        }
    }
    from
}

/// Timer tick: rearm + wake sleepers + maybe preempt (round-robin). `now` must match any RT-3 gate in the caller.
pub unsafe fn on_timer_tick_with_now(now: u64) {
    let p = addr_of_mut!((*local()).ticks);
    let v = read_volatile(p);
    write_volatile(p, v.wrapping_add(1));
    clear_irq_switch_request();
    let woken = wake_sleepers(now);
    let cur = (*local()).current;
    // EDF: refresh the running thread's deadline key each tick so a stale `edf_deadline_ns` cannot
    // block preemption after wake (idle thread 0 keeps `EDF_DEADLINE_IDLE` — never overwrite).
    if use_edf_sched() && cur != 0 {
        (*local()).threads[cur].edf_deadline_ns = now;
    }
    let next = if use_edf_sched() {
        let _ = woken;
        pick_edf(Event::Tick).unwrap_or(cur)
    } else {
        if cpu_id() != 0 {
            pick_next_runnable(cur)
        } else {
            woken.unwrap_or_else(|| pick_next_runnable(cur))
        }
    };
    if next != cur {
        let ok = try_request_switch(cur, next);
        if ok {
            (*local()).current = next;
        }
    }
    #[cfg(all(
        any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
        feature = "smp"
    ))]
    account_static(cur, cur != 0);
}

unsafe fn pick_next_for_syscall(from: usize) -> usize {
    pick_next_runnable(from)
}

/// Voluntary yield: runnable, switch to another runnable if any.
pub unsafe fn yield_current(_frame: *mut El1IrqFrame) {
    clear_irq_switch_request();
    let cur = (*local()).current;
    if use_edf_sched() && cur != 0 {
        (*local()).threads[cur].edf_deadline_ns = time::monotonic_ns();
    }
    let next = if use_edf_sched() {
        pick_edf(Event::Yield(cur)).unwrap_or(cur)
    } else {
        pick_next_for_syscall(cur)
    };
    if next != cur && try_request_switch(cur, next) {
        (*local()).current = next;
    }
    #[cfg(all(
        any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
        feature = "smp"
    ))]
    account_static(cur, false);
}

/// Sleep until `deadline` (monotonic ns); thread sleeps, another runnable runs.
pub unsafe fn sleep_until_current(_frame: *mut El1IrqFrame, deadline: u64) {
    clear_irq_switch_request();
    let cur = (*local()).current;
    /* Pick while `cur` is still runnable — otherwise [`pick_next_runnable`] skips `cur` and may return `cur` when only the idle slot is runnable, making `svc #26, x8=1` a no-op spin. */
    let next = if use_edf_sched() {
        pick_edf(Event::Sleep(cur)).unwrap_or(cur)
    } else {
        let candidate = pick_excluding(cur, true);
        // Yield may select self, sleep must fall back to idle.
        if candidate == cur { 0 } else { candidate }
    };
    if next == cur {
        arch_timer::rearm();
        return;
    }
    (*local()).threads[cur].state = ThreadState::Sleeping;
    (*local()).threads[cur].wake_at = deadline;
    if !try_request_switch(cur, next) {
        (*local()).threads[cur].state = ThreadState::Runnable;
        arch_timer::rearm();
        return;
    }
    (*local()).current = next;
    arch_timer::rearm();
    #[cfg(all(
        any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
        feature = "smp"
    ))]
    account_static(cur, false);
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
        #[cfg(board = "rpi4")]
        {
            uart::puts("PPI30=");
            uart::put_u64_decimal(crate::intr_count::arch_timer_interrupt_count());
            uart::puts(" ");
        }
        uart::puts("T=");
        uart::put_u64_decimal(ms);
        uart::puts("ms\n");
        #[cfg(all(board = "odroid_n2", feature = "smp"))]
        crate::board_smp::report();
        sleep_for_ns(1_000_000_000);
    }
}

pub fn sleep_for_ns(ns: u64) {
    let now = time::monotonic_ns();
    let deadline = now.saturating_add(ns);
    crate::native::sleep_until(deadline);
}

#[allow(dead_code)]
pub fn yield_cpu() {
    crate::native::yield_cpu();
}

#[must_use]
pub fn ipc_current_task() -> TaskId {
    // SAFETY: `(*local()).current` is always a valid thread index < `MAX_THREADS`.
    unsafe { TaskId::new((*local()).current as u16).unwrap() }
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
    crate::native::sleep_until(deadline);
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

/// Install jobs before enabling local IRQs. Each saved frame belongs to
/// exactly one PE; neither task stacks nor run queues are shared.
#[cfg(all(
    any(
        any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
        board = "odroid_n2"
    ),
    feature = "smp"
))]
pub unsafe fn install_job(
    role: kernel::topology::Role,
    pin: Option<usize>,
    stack: *mut [u8; 8192],
    entry: extern "C" fn(usize) -> !,
) -> bool {
    let cpu = local();
    let Some(i) = (1..MAX_THREADS).find(|&i| (*cpu).threads[i].saved_sp == 0) else {
        return false;
    };
    if !kernel::topology::admits(role, cpu_id(), pin, i - 1) {
        return false;
    }
    let sp = push_synthetic_frame(stack.cast(), 8192, entry as *const () as usize);
    (*(sp as *mut El1IrqFrame)).gpr[0] = cpu_id() as u64;
    (*cpu).threads[i] = Thread::new(i as u8);
    (*cpu).threads[i].saved_sp = sp;
    true
}

// Local IRQs remain masked from the empty check through the switch.
// None is the EL1 CPU0 probe; Some(source) is a scheduled EL0 receiver.
#[cfg(all(
    any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
    feature = "smp"
))]
pub unsafe fn wait_mail(frame: *mut El1IrqFrame, source: Option<TaskId>, deadline: u64) {
    let cur = (*local()).current;
    sleep_until_current(frame, deadline);
    if (*local()).current != cur {
        (*local()).threads[cur].state = ThreadState::MailWait(source);
    }
}
#[cfg(all(
    any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
    feature = "smp"
))]
pub unsafe fn wake_mail() {
    let cur = (*local()).current;
    let mut next = None;
    for i in 1..MAX_THREADS {
        let t = addr_of_mut!((*local()).threads[i]);
        if let ThreadState::MailWait(source) = (*t).state {
            if crate::primary::can_wake(i, source) {
                (*t).state = ThreadState::Runnable;
                next.get_or_insert(i);
            }
        }
    }
    if let Some(i) = next {
        if (*local()).current == 0 && try_request_switch(0, i) {
            (*local()).current = i;
        }
        arch_timer::rearm();
        account_static(cur, false);
    }
}

// Caller holds local IRQs masked through the matching TTBR0 write.
#[cfg(all(
    any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
    feature = "smp"
))]
pub unsafe fn current_root(root: u64) {
    (*local()).threads[(*local()).current].ttbr0_root = root;
}

#[cfg(all(
    any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
    feature = "smp"
))]
pub(crate) unsafe fn new_frame(pa: usize, size: usize, entry: extern "C" fn() -> !) -> u64 {
    push_synthetic_frame(pa as *const u8, size, entry as *const () as usize)
}
#[cfg(all(
    any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
    feature = "smp"
))]
pub(crate) unsafe fn switch_dynamic(old: *mut u64, sp: u64, root: u64) {
    assert!(sp != 0);
    (*local()).switch = SchedIrqSwitch {
        old_saved_sp: old,
        new_sp: sp,
        new_ttbr0: sched_resolved_ttbr0(root),
        do_switch: 1,
    };
    fence(Ordering::SeqCst);
}

#[cfg(all(
    any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
    feature = "smp"
))]
unsafe fn account_static(old: usize, tick: bool) {
    let l = &*local();
    let (mut ready, mut blocked) = (0, 0);
    for (i, t) in l.threads.iter().enumerate().skip(1) {
        if i != l.current && t.saved_sp == 0 {
            continue;
        }
        if t.is_runnable() {
            ready += 1
        } else {
            blocked += 1
        }
    }
    let switch = l.current != old;
    crate::primary::stats::static_point(l.current == 0, switch, tick && switch, ready, blocked)
}
