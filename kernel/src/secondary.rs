//! QEMU virt only: dense Aff0 CPU IDs, PSCI via HVC, no hotplug.
pub(crate) mod bare;
pub(crate) mod dynamic;
pub(crate) mod process;
pub(crate) mod stats;
use crate::{sched, time};
pub fn kill_on_irq(f: &mut crate::El1IrqFrame) {
    if (dynamic::active() && dynamic::stopping(dynamic::current()))
        || (sched::cpu_id() != 0 && process::enabled() && process::stopping(current()))
    {
        unsafe extern "C" {
            fn killed_job();
        }
        // Return to the fixed kernel continuation on the original EL1 stack.
        f.elr_el1 = killed_job as *const () as u64;
        f.spsr_el1 = 0x3c5;
    }
}
use core::arch::{asm, global_asm};
use core::sync::atomic::{
    AtomicU64,
    Ordering::{Acquire, Release},
};
use kernel::{
    bsp::{mmu, uart},
    topology::{MAX_CPUS, Plan, Role},
};

#[repr(align(128))]
struct Report {
    waits: AtomicU64,
    ipis: AtomicU64,
    role: core::sync::atomic::AtomicU8,
    checked: core::sync::atomic::AtomicBool,
    busy: AtomicU64,
    sleeper: AtomicU64,
}
static REPORTS: [Report; MAX_CPUS] = [const {
    Report {
        waits: AtomicU64::new(0),
        ipis: AtomicU64::new(0),
        role: core::sync::atomic::AtomicU8::new(0),
        checked: core::sync::atomic::AtomicBool::new(false),
        busy: AtomicU64::new(0),
        sleeper: AtomicU64::new(0),
    }
}; MAX_CPUS];

fn pinned(id: usize) -> bool {
    let mpidr: u64;
    unsafe {
        asm!("mrs {}, mpidr_el1",out(reg)mpidr,options(nostack));
    }
    sched::cpu_id() == id && mpidr & 0x00ff_00ff_ffff == id as u64
}
// CPU-bound worker: never calls yield. Publish once per timer interval.
extern "C" fn busy(id: usize) -> ! {
    if REPORTS[id].role.load(Acquire) == 3 {
        let start = crate::intr_count::arch_timer_interrupt_count();
        let end = time::monotonic_ns() + 20_000_000;
        while time::monotonic_ns() < end {
            core::hint::spin_loop();
        }
        let ctl: u64;
        unsafe {
            asm!("mrs {}, CNTP_CTL_EL0",out(reg)ctl,options(nostack));
        }
        if start != 0 || ctl & 1 != 0 || crate::intr_count::arch_timer_interrupt_count() != 0 {
            park()
        }
        let alarm = time::monotonic_ns() + 2_000_000;
        crate::native::sleep_until(alarm);
        if !pinned(id)
            || time::monotonic_ns() < alarm
            || crate::intr_count::arch_timer_interrupt_count() != 1
        {
            park()
        }
        REPORTS[id].busy.store(1, Release);
        echo(id)
    }
    let mut last = 0;
    loop {
        let irq = crate::intr_count::arch_timer_interrupt_count();
        if irq != last {
            if !pinned(id) {
                park()
            }
            REPORTS[id].busy.store(irq, Release);
            last = irq;
            if REPORTS[id].checked.load(Acquire) {
                echo(id);
            }
        }
        core::hint::spin_loop();
    }
}
extern "C" fn sleeper(id: usize) -> ! {
    let mut n = 0;
    loop {
        let deadline = time::monotonic_ns() + 2_000_000;
        crate::native::sleep_until(deadline);
        if !pinned(id) || time::monotonic_ns() < deadline {
            park()
        }
        if REPORTS[id].checked.load(Acquire) {
            run_assigned(id, 2);
            crate::native::sleep_until(u64::MAX);
            park()
        }
        n += 1;
        REPORTS[id].sleeper.store(n, Release);
        crate::native::yield_cpu();
    }
}

static ONLINE: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
#[repr(C, align(128))]
struct Stacks {
    boot: [u8; 16384],
    irq: [u8; 8192],
    jobs: [[u8; 8192]; 2],
}
#[unsafe(no_mangle)]
static mut PE_STACKS: [Stacks; MAX_CPUS - 1] = [const {
    Stacks {
        boot: [0; 16384],
        irq: [0; 8192],
        jobs: [[0; 8192]; 2],
    }
}; MAX_CPUS - 1];
global_asm!(r#"
.section .text.pe,"ax"
.balign 16
.global pe_start
pe_start:
    msr daifset, #0xf
    msr spsel, #1
    ldr x9, =PE_STACKS
    sub x10, x0, #1
    mov x11, #{stride}
    madd x9, x10, x11, x9
    add sp, x9, #{top}
    b pe_rust
"#,stride=const size_of::<Stacks>(),top=const core::mem::offset_of!(Stacks,boot)+16384);
unsafe extern "C" {
    #[cfg(board = "qemu_virt")]
    fn pe_start();
}
#[unsafe(no_mangle)]
extern "C" fn pe_rust(id: usize) -> ! {
    unsafe {
        mmu::activate_identity(mmu::default_kernel_ttbr0());
        let mpidr: u64;
        let el: u64;
        asm!("mrs {}, mpidr_el1","mrs {}, CurrentEL",out(reg)mpidr,out(reg)el,options(nostack));
        if mpidr & 0x00ff_00ff_ffff != id as u64 || el != 4 {
            park()
        }
        let irq = core::ptr::addr_of_mut!(PE_STACKS[id - 1].irq)
            .cast::<u8>()
            .add(8192);
        sched::bind(id, irq as usize);
        asm!("msr VBAR_EL1, {}","isb",in(reg)core::ptr::addr_of!(crate::vectors),options(nostack));
    }
    let role = match REPORTS[id].role.load(Acquire) {
        1 => Role::Shared,
        2 => Role::Isolated,
        3 => Role::Dedicated,
        4 => bare::enter(id),
        _ => park(),
    };
    unsafe {
        sched::init_idle();
        let jobs = core::ptr::addr_of_mut!(PE_STACKS[id - 1].jobs).cast::<[u8; 8192]>();
        let placement = if role == Role::Shared { None } else { Some(id) };
        if !sched::install_job(role, placement, jobs, busy) {
            park()
        }
        if sched::install_job(role, Some(id), jobs.add(1), sleeper) != (role != Role::Dedicated) {
            park()
        }
    }
    #[cfg(board = "qemu_virt")]
    kernel::bsp::gic::init_local(id);
    #[cfg(board = "rpi4")]
    kernel::bsp::gic::init_local();
    if role == Role::Shared {
        kernel::bsp::gic::enable_mail();
    }
    // Dispatch the first job via SVC, not a periodic kick.
    unsafe {
        asm!("msr daifclr, #3", "isb", options(nostack));
    }
    ONLINE[id].store(1, Release);
    crate::native::yield_cpu();
    loop {
        unsafe {
            asm!("wfi", options(nostack));
        }
    }
}
fn park() -> ! {
    loop {
        unsafe { asm!("wfe", options(nostack)) }
    }
}

#[cfg(board = "rpi4")]
global_asm!(
    r#"
.section .text.pe,"ax"
.balign 16
.global pi4_pe
pi4_pe:
    msr daifset,#0xf
    mrs x0,mpidr_el1
    and x0,x0,#255
    mrs x1,CurrentEL
    cmp x1,#4
    b.eq pe_start
    mov x1,#0x80000000
    msr hcr_el2,x1
    mov x1,#3
    msr cnthctl_el2,x1
    msr cntvoff_el2,xzr
    msr cptr_el2,xzr
    mrs x1,sctlr_el1
    bic x1,x1,#1
    bic x1,x1,#4
    msr sctlr_el1,x1
    mov x1,#0x3c5
    msr spsr_el2,x1
    adr x1,pe_start
    msr elr_el2,x1
    eret
"#
);
#[cfg(board = "rpi4")]
unsafe extern "C" {
    fn pi4_pe();
}
pub fn start(plan: &Plan) {
    #[cfg(board = "rpi4")]
    assert!(plan.count <= 4);
    for id in 1..plan.count {
        REPORTS[id].role.store(
            match plan.roles[id] {
                Role::Shared => 1,
                Role::Isolated => 2,
                Role::Dedicated => 3,
                Role::Bare => 4,
            },
            Release,
        );
        #[cfg(board = "rpi4")]
        let status = unsafe {
            // Firmware armstub waits in EL2 on the low-memory spin table.
            let slot = (0xd8 + 8 * id) as *mut u64;
            slot.write_volatile(pi4_pe as *const () as u64);
            asm!("dc cvac, {}", "dsb sy","sev",in(reg)slot,options(nostack));
            0u64
        };
        #[cfg(board = "qemu_virt")]
        let status: u64;
        #[cfg(board = "qemu_virt")]
        unsafe {
            asm!("dsb sy","hvc #0",
    inlateout("x0") 0xc4000003u64=>status,
    inlateout("x1")id=>_,inlateout("x2")pe_start as *const () as usize=>_,
    inlateout("x3")id=>_,clobber_abi("C"),options(nostack));
        }
        uart::puts("smp: CPU");
        uart::put_u64_decimal(id as u64);
        uart::puts(" ");
        uart::puts(plan.roles[id].name());
        let deadline = time::monotonic_ns() + 2_000_000_000;
        while ONLINE[id].load(Acquire) == 0 {
            if status != 0 || time::monotonic_ns() >= deadline {
                uart::puts(" CPU_ON failed or timed out\n");
                panic!()
            }
            core::hint::spin_loop();
        }
        uart::puts(" online\n");
    }
    // Observe progress across all PEs after the last CPU_ON, not just
    // individual boot acknowledgements. Only CPU0 writes the console.
    let before = REPORTS
        .each_ref()
        .map(|r| (r.busy.load(Acquire), r.sleeper.load(Acquire)));
    let deadline = time::monotonic_ns() + 2_000_000_000;
    for id in 1..plan.count {
        let r = &REPORTS[id];
        if plan.roles[id] == Role::Bare {
            bare::verify(id);
            continue;
        }
        let paired = plan.roles[id] != Role::Dedicated;
        loop {
            let ticks = r.busy.load(Acquire);
            let wakes = r.sleeper.load(Acquire);
            if (paired && ticks >= before[id].0 + 5 && wakes >= before[id].1 + 3)
                || (!paired && ticks == 1 && wakes == 0)
            {
                if !paired {
                    uart::puts("smp: dedicated quiet=20ms ticks=0 deadline_irqs=1\n");
                }
                uart::puts("smp: CPU");
                uart::put_u64_decimal(id as u64);
                uart::puts(" timer_irqs=");
                uart::put_u64_decimal(ticks);
                uart::puts(" wakes=");
                uart::put_u64_decimal(wakes);
                uart::puts(" affinity OK\n");
                r.checked.store(true, Release);
                break;
            }
            if time::monotonic_ns() > deadline {
                uart::puts("smp: no progress CPU");
                uart::put_u64_decimal(id as u64);
                uart::puts(" timer_irqs=");
                uart::put_u64_decimal(ticks);
                uart::puts(" wakes=");
                uart::put_u64_decimal(wakes);
                uart::puts("\n");
                panic!()
            }
            core::hint::spin_loop();
        }
    }
    check_ipi(plan);
    check_mail(plan);
    if DEMO.load(Acquire) != 0 {
        release_jobs();
        verify_pair();
    }
}

pub fn notify(cpu: usize) -> bool {
    if cpu >= MAX_CPUS || ONLINE[cpu].load(Acquire) == 0 || REPORTS[cpu].role.load(Acquire) != 1 {
        return false;
    }
    kernel::bsp::gic::send_mail(cpu);
    true
}
pub fn on_mail() {
    let r = &REPORTS[sched::cpu_id()];
    r.ipis.fetch_add(1, Release);
    unsafe {
        sched::wake_mail();
    }
}
fn check_ipi(plan: &Plan) {
    for id in 1..plan.count {
        let shared = plan.roles[id] == Role::Shared;
        if notify(id) != shared {
            panic!()
        }
        let deadline = time::monotonic_ns() + 1_000_000_000;
        while shared && REPORTS[id].ipis.load(Acquire) == 0 {
            if time::monotonic_ns() > deadline {
                uart::puts("smp: IPI timeout\n");
                panic!()
            }
            core::hint::spin_loop();
        }
    }
    for id in 1..plan.count {
        if REPORTS[id].ipis.load(Acquire) != u64::from(plan.roles[id] == Role::Shared) {
            panic!()
        }
    }
    uart::puts("smp: targeted SGI OK\n");
}

use crate::native::mail;
use kernel::{
    ipc::IpcError,
    mail::{Packet, Slot},
};
static LANES: [[Slot; MAX_CPUS]; MAX_CPUS] =
    [const { [const { Slot::empty() }; MAX_CPUS] }; MAX_CPUS];

// Trusted EL1 only. The caller never supplies its own identity.
pub unsafe fn mail_call(frame: *mut crate::El1IrqFrame) -> Result<(), IpcError> {
    let me = sched::cpu_id();
    let regs = unsafe { &mut (*frame).gpr };
    if regs[8] == mail::WAIT_TASK {
        let source = task(regs[0]).ok_or(IpcError::NoSuchTask)?;
        let local = sched::ipc_current_task().raw() as usize;
        if me == 0 || assigned(me, local).is_none() {
            return Err(IpcError::NoSuchTask);
        }
        if !can_wake(local, Some(source)) {
            BLOCKS.fetch_add(1, Release);
            if REPORTS[me].role.load(Acquire) == 1 {
                unsafe {
                    sched::wait_mail(frame, Some(source), regs[1]);
                }
            } else {
                unsafe {
                    sched::sleep_until_current(frame, regs[1].min(time::monotonic_ns() + 50_000));
                }
            }
        }
        return Ok(());
    }
    let peer = regs[0] as usize;
    if peer >= MAX_CPUS
        || peer == me
        || REPORTS[peer].role.load(Acquire) == 4
        || (peer != 0 && ONLINE[peer].load(Acquire) == 0)
    {
        return Err(IpcError::NoSuchTask);
    }
    if regs[8] == mail::WAIT {
        if REPORTS[me].role.load(Acquire) != 1 || sched::ipc_current_task().raw() != 1 {
            return Err(IpcError::NoSuchTask);
        }
        if !LANES[peer][me].ready() {
            unsafe {
                sched::wait_mail(frame, None, u64::MAX);
                REPORTS[me].waits.fetch_add(1, Release);
            }
        }
        return Ok(());
    }
    let p = regs[1] as *mut Packet;
    if p.is_null() || !p.is_aligned() {
        return Err(IpcError::BadPointer);
    }
    if regs[8] == mail::SEND {
        LANES[me][peer].send(unsafe { &*p })?;
        notify(peer);
    } else {
        unsafe {
            p.write(LANES[peer][me].recv()?);
        }
    }
    Ok(())
}

const ROUNDS: u64 = 256;
fn echo(id: usize) -> ! {
    let shared = REPORTS[id].role.load(Acquire) == 1;
    let mut p = Packet::EMPTY;
    for _ in 0..ROUNDS {
        loop {
            match mail::recv(0, &mut p) {
                Ok(()) => break,
                Err(IpcError::Empty) if shared => mail::wait(),
                Err(IpcError::Empty) => core::hint::spin_loop(),
                _ => park(),
            }
        }
        if !pinned(id) {
            park()
        }
        // Distinguish the return path from an echo of stale request data.
        p.data[255] ^= id as u8;
        if mail::send(0, &p).is_err() {
            park()
        }
    }
    if shared && dynamic::ENABLED.load(Acquire) != 0 {
        dynamic::takeover()
    }
    run_assigned(id, 1);
    // No workload after this bounded bring-up demo.
    crate::native::sleep_until(u64::MAX);
    park()
}
fn check_mail(plan: &Plan) {
    let mut response = Packet::EMPTY;
    for id in 1..plan.count {
        if plan.roles[id] == Role::Bare {
            continue;
        }
        let deadline = time::monotonic_ns() + 3_000_000_000;
        if plan.roles[id] == Role::Shared {
            while REPORTS[id].waits.load(Acquire) == 0 {
                if time::monotonic_ns() >= deadline {
                    uart::puts("smp: wait timeout\n");
                    panic!()
                }
                core::hint::spin_loop();
            }
        }
        for n in 0..ROUNDS {
            let mut p = Packet {
                len: 256,
                data: [n as u8; 256],
            };
            p.data[..8].copy_from_slice(&n.to_le_bytes());
            p.data[8..10].copy_from_slice(b"pi");
            if mail::send(id, &p).is_err() {
                uart::puts("smp: mail send failed\n");
                panic!()
            }
            p.data[255] ^= id as u8;
            loop {
                match mail::recv(id, &mut response) {
                    Ok(()) if response == p => break,
                    Err(IpcError::Empty) if time::monotonic_ns() < deadline => {
                        core::hint::spin_loop()
                    }
                    _ => {
                        uart::puts("smp: mail timeout or mismatch CPU");
                        uart::put_u64_decimal(id as u64);
                        uart::puts("\n");
                        panic!()
                    }
                }
            }
        }
        let ipis = REPORTS[id].ipis.load(Acquire);
        if (plan.roles[id] == Role::Shared && ipis <= 1)
            || (plan.roles[id] != Role::Shared && ipis != 0)
        {
            panic!()
        }
        uart::puts("smp: CPU0 <-> CPU");
        uart::put_u64_decimal(id as u64);
        uart::puts(" ");
        for &b in &response.data[8..10] {
            uart::putb(b);
        }
        uart::puts(" rounds=");
        uart::put_u64_decimal(ROUNDS);
        uart::puts(" SGI=");
        uart::put_u64_decimal(ipis);
        uart::puts("\n");
    }
}

use kernel::topology::JOBS;
static ROUTE: [AtomicU64; JOBS] = [const { AtomicU64::new(0) }; JOBS];
static RESULTS: [AtomicU64; JOBS] = [const { AtomicU64::new(0) }; JOBS];
static RECEIVED: [AtomicU64; JOBS] = [const { AtomicU64::new(0) }; JOBS];
static DEMO: AtomicU64 = AtomicU64::new(0);
static GO: AtomicU64 = AtomicU64::new(0);
static TICKS: [AtomicU64; JOBS] = [const { AtomicU64::new(0) }; JOBS];
pub fn release_jobs() {
    GO.store(1, Release);
}
pub fn has_jobs() -> bool {
    dynamic::ENABLED.load(Acquire) != 0 || ROUTE[0].load(Acquire) != 0
}
pub unsafe fn prepare_jobs(
    plan: &Plan,
    boot: &[u8],
    user: Option<&[u8]>,
    fs: &kernel::ramfs::RamFs<'_>,
) {
    let devfs = user == Some(b"user=devfs");
    let unified = user == Some(b"user=unified");
    let net = unified || matches!(user, Some(b"user=net" | b"user=nettest"));
    let drivers = user == Some(b"user=drivers");
    let device_profile = boot
        .split(|b| b.is_ascii_whitespace() || *b == 0)
        .any(|s| s == b"drivers=virt");
    if net
        || devfs
        || drivers
        || user == Some(b"user=dynamic")
        || boot
            .split(|b| b.is_ascii_whitespace() || *b == 0)
            .any(|s| s.starts_with(b"dynroot="))
    {
        let root = boot
            .split(|b| b.is_ascii_whitespace() || *b == 0)
            .find_map(|s| s.strip_prefix(b"dynroot="))
            .unwrap_or(b"/sbin/dyninit");
        let root = if devfs {
            assert!(plan.count >= 4 && (1..=3).all(|n| plan.roles[n] == Role::Shared));
            dynamic::console::ENABLE.store(2, Release);
            &b"/sbin/devinit"[..]
        } else if unified {
            dynamic::console::ENABLE.store(1, Release);
            &b"/sbin/init"[..]
        } else if net {
            &b"/sbin/netinit"[..]
        } else if drivers {
            &b"/sbin/drvinit"[..]
        } else {
            root
        };
        #[cfg(board = "rpi4")]
        assert!(
            !net && !drivers && !device_profile,
            "virtual devices unavailable"
        );
        #[cfg(board = "qemu_virt")]
        if net {
            dynamic::driver::ENABLE.store(2, Release);
            dynamic::virtio::TEST.store((user == Some(b"user=nettest")) as u64, Release)
        } else if device_profile || drivers {
            dynamic::driver::ENABLE.store(1, Release)
        }
        assert!(plan.count > 1 && plan.roles[1] == Role::Shared);
        #[cfg(board = "rpi4")]
        if (root == b"/sbin/ioinit" || devfs)
            && boot
                .split(|b| b.is_ascii_whitespace() || *b == 0)
                .any(|s| s == b"drivers=header")
        {
            dynamic::header::ENABLE.store(1, Release);
        }
        unsafe { dynamic::boot(fs, root) };
        DEMO.store(
            if drivers || user == Some(b"user=nettest") || user == Some(b"user=dynamic") {
                17
            } else {
                0
            },
            Release,
        );
        return;
    }
    let (demo, args): (u64, &[u8]) = match user {
        Some(b"user=pi") => (1, b"job=1:/sbin/init job=2:/sbin/init"),
        Some(b"user=pi-fault") => (2, b"job=1:/sbin/init job=2:/sbin/init"),
        Some(b"user=preempt") => (3, b"job=1:/sbin/init job=1:/sbin/init"),
        Some(b"user=quad") => (
            4,
            b"job=1:/sbin/init job=2:/sbin/init job=1:/sbin/init job=2:/sbin/init",
        ),
        Some(b"user=local") => (5, b"job=1:/sbin/init job=1:/sbin/init"),
        Some(b"user=contract") => (7, b"job=1:/sbin/init job=2:/sbin/init"),
        Some(b"user=donate") => (8, b"job=1:/sbin/init job=2:/sbin/init job=2:/sbin/init"),
        Some(b"user=aspace") => (
            16,
            b"job=1:/sbin/ascheck job=2:/sbin/aschild job=1:/sbin/aschild",
        ),
        Some(b"user=bird") => (15, b"job=1:/sbin/bird job=2:/sbin/capd job=1:/sbin/pltest"),
        Some(b"user=proc") => (
            14,
            b"job=1:/sbin/procd job=2:/sbin/pltest job=1:/sbin/pltest",
        ),
        Some(b"user=caps") => (
            13,
            b"job=1:/sbin/capd job=2:/sbin/captest job=1:/sbin/captest",
        ),
        Some(b"user=heap") => (
            11,
            b"job=1:/sbin/init job=2:/sbin/init job=1:/sbin/init job=2:/sbin/init",
        ),
        Some(b"user=heap-fault") => (12, b"job=1:/sbin/init job=2:/sbin/init"),
        Some(b"user=load") => (
            10,
            b"job=1:/sbin/init job=2:/sbin/init job=1:/sbin/init job=2:/sbin/init",
        ),
        Some(b"user=cycle") => (9, b"job=1:/sbin/init job=2:/sbin/init"),
        Some(b"user=gone") => (6, b"job=1:/sbin/init job=2:/sbin/init"),
        _ => (0, boot),
    };
    DEMO.store(demo, Release);
    let list = kernel::topology::jobs(plan, args).unwrap_or_else(|_| {
        uart::puts("smp: invalid job placement\n");
        panic!()
    });
    let count = list.iter().flatten().count();
    let mut policy = if demo == 0 {
        Policy::parse(boot, count).expect("invalid job policy")
    } else {
        Policy::default()
    };
    let pool = matches!(demo, 14 | 15 | 16)
        || (demo == 0
            && boot
                .split(|b| b.is_ascii_whitespace())
                .any(|w| w == b"procroot=0"));
    if pool {
        assert!(
            list.iter()
                .flatten()
                .all(|j| plan.roles[j.cpu] == Role::Shared)
        );
        assert!(policy.send | policy.cancel | policy.observe | policy.priorities == 0);
        CAPS.bootstrap(0);
        process::boot(count);
    } else if demo == 13 {
        policy = Policy::parse(b"grant=0:1 grant=1:0 grant=2:1", count).unwrap();
        CAPS.bootstrap(0);
    } else if demo == 7 {
        policy = Policy::parse(b"grant=0:1 grant=1:0 cancel=1:0 observe=0:1", count).unwrap();
    } else if demo == 10 {
        policy = Policy::parse(
            b"grant=0:1 grant=1:0 observe=2:0 observe=3:1 observe=0:2 observe=0:3",
            count,
        )
        .unwrap();
    } else if demo == 8 {
        policy = Policy::parse(
            b"grant=1:0 prio=0:9 prio=1:1 prio=2:5 observe=2:1 observe=0:2 observe=0:1",
            count,
        )
        .unwrap();
    } else if demo != 0 {
        for i in 0..count {
            policy.send |= bit(i, i ^ 1);
        }
    }
    if !pool
        && demo == 0
        && boot
            .split(|b| b.is_ascii_whitespace())
            .any(|w| w == b"caproot=0")
    {
        CAPS.bootstrap(0);
    }
    BASE.store(policy.priorities, Release);
    SEND.store(policy.send, Release);
    CANCEL.store(policy.cancel, Release);
    OBSERVE.store(policy.observe, Release);
    for (i, j) in list.iter().flatten().enumerate() {
        let image = fs.read(j.path).expect("job not found");
        let mut block = [0; 256];
        if demo != 0 {
            block[0] = i as u8 + 1;
            block[1] = (demo == 2) as u8;
            block[2] = demo as u8;
        } else {
            block[..j.path.len()].copy_from_slice(j.path);
            if pool && i == 0 {
                let path = list[1].unwrap().path;
                block.fill(0);
                block[..path.len()].copy_from_slice(path);
            }
        }
        unsafe {
            if pool && i != 0 {
                process::register(i, j.path, image);
            } else {
                crate::el0::prepare_job(i, image, &block, 0);
            }
        }
        ROUTE[i].store((j.cpu * 4 + j.local) as u64, Release);
        uart::puts("smp: TaskId=");
        uart::put_u64_decimal(i as u64);
        uart::puts(" CPU");
        uart::put_u64_decimal(j.cpu as u64);
        uart::puts("\n");
    }
}
fn assigned(cpu: usize, local: usize) -> Option<usize> {
    ROUTE
        .iter()
        .position(|v| v.load(Acquire) == (cpu * 4 + local) as u64)
}
fn current() -> usize {
    assigned(sched::cpu_id(), sched::ipc_current_task().raw() as usize).unwrap()
}
pub fn note_user_tick() {
    if sched::cpu_id() != 0 {
        TICKS[current()].fetch_add(1, Release);
    }
}
fn run_assigned(cpu: usize, local: usize) {
    let Some(i) = assigned(cpu, local) else {
        return;
    };
    while GO.load(Acquire) == 0 {
        crate::native::sleep_until(time::monotonic_ns() + 1_000_000);
    }
    assert_eq!(STARTED[i].swap(1, Release), 0);
    if matches!(DEMO.load(Acquire), 11 | 12) {
        crate::heap::smoke();
    }
    if process::enabled() && i != 0 {
        return process::runner(i);
    }
    let status = unsafe { crate::el0::run_job(i) };
    CAPS.exit(i);
    RESULTS[i].store(status, Release);
    if process::enabled() {
        process::shutdown()
    }
    for cpu in 1..MAX_CPUS {
        if ROUTE.iter().any(|r| r.load(Acquire) / 4 == cpu as u64) {
            notify(cpu);
        }
    }
}
use kernel::ipc::TaskId;
use kernel::job_policy::{CANCELLED, DENIED, Graph, NOT_WAITING, Policy, TIMEOUT, bit};
static GRAPH: Graph = Graph::new();
static BASE: AtomicU64 = AtomicU64::new(0);
static SEND: AtomicU64 = AtomicU64::new(0);
static CANCEL: AtomicU64 = AtomicU64::new(0);
static OBSERVE: AtomicU64 = AtomicU64::new(0);
static EXIT_CODE: [AtomicU64; JOBS] = [const { AtomicU64::new(0) }; JOBS];
static STARTED: [AtomicU64; JOBS] = [const { AtomicU64::new(0) }; JOBS];
pub fn priorities(cpu: usize) -> [u8; 4] {
    let mut out = [0; 4];
    let base = BASE.load(Acquire);
    if base != 0 && GO.load(Acquire) != 0 {
        let p = GRAPH.effective(base);
        for i in 0..JOBS {
            let route = ROUTE[i].load(Acquire) as usize;
            if route / 4 == cpu && RESULTS[i].load(Acquire) == 0 {
                out[route % 4] = p[i];
            }
        }
    }
    out
}
fn permit(mask: &AtomicU64, i: usize, j: usize) -> bool {
    mask.load(Acquire) & bit(i, j) != 0
}
fn signal(i: usize) {
    notify(ROUTE[i].load(Acquire) as usize / 4);
}
fn link_wait(i: usize, peer: usize, join: bool) -> Result<(), u64> {
    GRAPH.link(i, peer, join, |dst, src, waiting_exit| {
        RESULTS[src].load(Acquire) != 0 || (!waiting_exit && BOXES[src][dst].ready())
    })
}
fn block(i: usize, t: TaskId, deadline: u64) -> Result<(), u64> {
    let peer = t.raw() as usize;
    let now = time::monotonic_ns();
    if deadline <= now {
        MAX_LATE.fetch_max(now - deadline, Release);
        return Err(TIMEOUT);
    }
    if RESULTS[peer].load(Acquire) != 0 || BOXES[peer][i].ready() {
        return Ok(());
    }
    if let Err(e) = link_wait(i, peer, false) {
        if RESULTS[peer].load(Acquire) != 0 || BOXES[peer][i].ready() {
            return Ok(());
        }
        return Err(e);
    }
    mail::wait_task(t, deadline);
    if GRAPH.finish(i) {
        return Err(CANCELLED);
    }
    Ok(())
}

static MAX_LATE: AtomicU64 = AtomicU64::new(0);
static BLOCKS: AtomicU64 = AtomicU64::new(0);
static CAPS: kernel::caps::Table = kernel::caps::Table::empty();
static INBOX: [[Slot; JOBS]; JOBS] = [const { [const { Slot::empty() }; JOBS] }; JOBS];
fn cap_call(i: usize, op: u64, a: u64, b: u64, c: u64) -> (u64, u64) {
    let active = |id: u64| task(id).is_some() && RESULTS[id as usize].load(Acquire) == 0;
    let denied = (0, DENIED);
    match op {
        40 if active(a) && active(b) && c <= 1 => CAPS
            .issue(i, a as usize, b as usize, c == 1)
            .map_or(denied, |h| (h, 0)),
        41 if CAPS.revoke(i, a) => (0, 0),
        42 => {
            let Some(dst) = CAPS.target(i, a) else {
                return denied;
            };
            if !active(dst as u64) {
                return (0, 4);
            }
            let mut p = Packet::EMPTY;
            p.len = 8;
            p.data[..8].copy_from_slice(&b.to_le_bytes());
            if INBOX[i][dst].send(&p).is_err() {
                return (0, 2);
            }
            (0, 0)
        }
        43 if task(a).is_some() => match INBOX[a as usize][i].recv() {
            Ok(p) => (u64::from_le_bytes(p.data[..8].try_into().unwrap()), 0),
            Err(_) => (0, 1),
        },
        44 if active(b) && CAPS.copy_send(i, a, b as usize) => (0, 0),
        _ => denied,
    }
}
static BOXES: [[Slot; JOBS]; JOBS] = [const { [const { Slot::empty() }; JOBS] }; JOBS];
fn task(raw: u64) -> Option<TaskId> {
    let t = TaskId::new(raw.try_into().ok()?)?;
    (ROUTE[t.raw() as usize].load(Acquire) != 0).then_some(t)
}
pub fn can_wake(local: usize, source: Option<TaskId>) -> bool {
    let Some(t) = source else {
        return LANES[0][sched::cpu_id()].ready();
    };
    let src = t.raw() as usize;
    let dst = assigned(sched::cpu_id(), local).unwrap();
    if process::enabled() {
        return process::ready(dst, src);
    }
    GRAPH.cancelled(dst) || RESULTS[src].load(Acquire) != 0 || BOXES[src][dst].ready()
}
// Only register values cross the EL0 boundary. Caller identity is never supplied by EL0.
pub fn job_call(regs: &mut [u64; 20], esr: u64) -> u64 {
    if dynamic::active() {
        return dynamic::syscall(regs, esr);
    }
    let i = current();
    if cfg!(debug_assertions) || DEMO.load(Acquire) != 0 {
        assert_asid(i);
    }
    if process::stopping(i) {
        return 4;
    }
    if regs[8] == 5 && esr >> 26 == 0x15 && esr & 0xffff == crate::native::GATE {
        regs[0] = crate::el0::job_write(i, regs[0], regs[1]);
        return 0;
    }

    if esr >> 26 != 0x15 {
        let far: u64;
        unsafe {
            asm!("mrs {},far_el1",out(reg)far);
        }
        if DEMO.load(Acquire) == 16 {
            uart::puts("AS fault EC=");
            uart::put_u64_decimal(esr >> 26);
            uart::puts(" ISS=");
            uart::put_u64_decimal(esr & 127);
            uart::puts(" FAR=");
            uart::put_u64_decimal(far);
            uart::puts("\n");
        }
        return if esr >> 26 == 0x24 && esr & 0x7f == 0x4f && far == 0x1_0000_0000 {
            2
        } else {
            3
        };
    }
    if esr & 0xffff != crate::native::GATE {
        return 3;
    }
    if process::enabled() && matches!(regs[8],12..=14|18..=25) {
        regs[0] = 0;
        regs[1] = DENIED;
        return 0;
    }
    regs[0] = match regs[8] {
        50..=58 | 60 => match process::invoke(i, regs[8], regs[0], regs[1], regs[2], regs[3]) {
            Ok(v) => {
                regs[1] = 0;
                v
            }
            Err(e) => {
                regs[1] = e;
                0
            }
        },
        6 => {
            EXIT_CODE[i].store(regs[0], Release);
            if regs[0] != 0 && DEMO.load(Acquire) != 0 && (!process::enabled() || i == 0) {
                uart::puts("job exit ");
                uart::put_u64_decimal(i as u64);
                uart::puts(" code ");
                uart::put_u64_decimal(regs[0]);
                uart::puts("\n");
            }
            return if regs[0] == 0 || (process::enabled() && i != 0) {
                1
            } else {
                3
            };
        }
        16 if DEMO.load(Acquire) != 0 => TICKS[0].load(Acquire),
        40..=44 => {
            let (v, e) = if process::enabled() {
                process::cap(i, regs[8], regs[0], regs[1], regs[2])
                    .map_or_else(|e| (0, e), |v| (v, 0))
            } else {
                cap_call(i, regs[8], regs[0], regs[1], regs[2])
            };
            regs[1] = e;
            v
        }
        30..=33 => crate::el0::heap_call(i, regs[8], regs[0], regs[1]),
        26 => time::monotonic_ns(),
        27 => u64::from(GRAPH.effective(BASE.load(Acquire))[i]),
        23..=25 => {
            let Some(t) = task(regs[1]) else {
                regs[1] = 3;
                return 0;
            };
            let peer = t.raw() as usize;
            if peer == i {
                regs[1] = 3;
                return 0;
            }
            regs[1] = 0;
            if regs[8] == 23 {
                if !permit(&CANCEL, i, peer) {
                    regs[1] = DENIED;
                } else if GRAPH.cancel(peer) {
                    signal(peer);
                } else {
                    regs[1] = NOT_WAITING;
                }
                0
            } else if !permit(&OBSERVE, i, peer) {
                regs[1] = DENIED;
                0
            } else {
                loop {
                    let status = RESULTS[peer].load(Acquire);
                    if status != 0 {
                        regs[2] = EXIT_CODE[peer].load(Acquire);
                        break status + 1;
                    }
                    if regs[8] == 24 {
                        break STARTED[peer].load(Acquire);
                    }
                    let now = time::monotonic_ns();
                    if now >= regs[0] {
                        regs[1] = TIMEOUT;
                        break 0;
                    }
                    if let Err(e) = link_wait(i, peer, true) {
                        regs[1] = e;
                        break 0;
                    }
                    if RESULTS[peer].load(Acquire) == 0 && !GRAPH.cancelled(i) {
                        crate::native::sleep_until(regs[0].min(now.saturating_add(50_000)));
                    }
                    if GRAPH.finish(i) {
                        regs[1] = CANCELLED;
                        break 0;
                    }
                }
            }
        }
        12..=14 | 18..=22 => {
            let Some(t) = task(regs[1]) else {
                regs[1] = 3;
                return 0;
            };
            let peer = t.raw() as usize;
            if peer == i {
                regs[1] = 3;
                return 0;
            }
            let op = regs[8];
            let sending = op == 12 || op == 18;
            let bytes = matches!(op, 18..=20 | 22);
            let deadline = if matches!(op, 21 | 22) {
                regs[3]
            } else {
                u64::MAX
            };
            if !(if sending {
                permit(&SEND, i, peer)
            } else {
                permit(&SEND, peer, i)
            }) {
                regs[1] = DENIED;
                return 0;
            }

            regs[1] = 0;
            if op == 12 || op == 18 {
                let mut p = Packet::EMPTY;
                if op == 12 {
                    p.len = 8;
                    p.data[..8].copy_from_slice(&regs[0].to_le_bytes());
                } else if !crate::el0::job_input(i, regs[0], regs[2], &mut p) {
                    regs[1] = 5;
                    return 0;
                }
                if RESULTS[peer].load(Acquire) != 0 {
                    regs[1] = 4
                } else if BOXES[i][peer].send(&p).is_err() {
                    regs[1] = 2
                } else {
                    notify(ROUTE[peer].load(Acquire) as usize / 4);
                }
                0
            } else {
                loop {
                    let done = RESULTS[peer].load(Acquire) != 0;
                    match BOXES[peer][i].recv_if(|p| {
                        if bytes {
                            crate::el0::job_output(i, regs[0], regs[2], p)
                        } else {
                            p.len == 8
                        }
                    }) {
                        Ok(p) => {
                            RECEIVED[i].fetch_add(1, Release);
                            break if bytes {
                                u64::from(p.len)
                            } else {
                                u64::from_le_bytes(p.data[..8].try_into().unwrap())
                            };
                        }
                        Err(IpcError::Empty) => {}
                        Err(_) => {
                            regs[1] = 5;
                            break 0;
                        }
                    }
                    if done || op == 13 || op == 19 {
                        regs[1] = if done { 4 } else { 1 };
                        break 0;
                    }
                    if let Err(e) = block(i, t, deadline) {
                        regs[1] = e;
                        break 0;
                    }
                }
            }
        }
        17 => i as u64,
        _ => return 3,
    };
    0
}
fn assert_asid(i: usize) {
    let root: u64;
    unsafe {
        asm!("mrs {},ttbr0_el1",out(reg)root,options(nostack,nomem));
    }
    assert_eq!(root >> 48, (i + 1) as u64);
}
fn verify_pair() {
    let deadline = time::monotonic_ns()
        + if matches!(DEMO.load(Acquire), 10 | 14 | 15 | 16 | 17) {
            25_000_000_000
        } else {
            5_000_000_000
        };
    if DEMO.load(Acquire) == 3 {
        while RESULTS[1].load(Acquire) == 0 {
            assert!(time::monotonic_ns() < deadline);
        }
        assert!(
            RESULTS[1].load(Acquire) == 1
                && TICKS[0].load(Acquire) > 0
                && RESULTS[0].load(Acquire) == 0
        );
        uart::puts("smp: EL0 spinner preempted, witness exited\n");
        return;
    }
    let mode = DEMO.load(Acquire);
    if matches!(mode, 14 | 15 | 16 | 17) {
        while RESULTS[0].load(Acquire) == 0 {
            assert!(time::monotonic_ns() < deadline)
        }
        assert_eq!(RESULTS[0].load(Acquire), 1);
        assert_eq!(
            crate::ram::free() + bare::pinned_pages(),
            crate::ram::initial()
        );
        uart::puts("proc: lifecycle OK\n");
        return;
    }
    if mode == 13 {
        for result in RESULTS.iter().take(3) {
            while result.load(Acquire) == 0 {
                assert!(time::monotonic_ns() < deadline)
            }
            assert_eq!(result.load(Acquire), 1);
        }
        uart::puts("caps: EL0 policy and revocation OK\n");
        return;
    }
    if mode == 11 || mode == 12 {
        let n = if mode == 11 { 4 } else { 2 };
        for i in 0..n {
            while RESULTS[i].load(Acquire) == 0 {
                assert!(time::monotonic_ns() < deadline)
            }
            assert_eq!(
                RESULTS[i].load(Acquire),
                if i == 1 && mode == 12 { 2 } else { 1 }
            );
            assert_eq!(RECEIVED[i].load(Acquire), 256);
        }
        assert_eq!(crate::heap::RAM.used_pages(), 0);
        assert_eq!(
            crate::ram::free() + bare::pinned_pages(),
            crate::ram::initial()
        );
        assert_eq!(crate::heap::RAM.cached_live(), 0);
        uart::puts(if mode == 11 {
            "mm: four jobs reclaimed\n"
        } else {
            "mm: RX fault reclaimed\n"
        });
        return;
    }
    if mode >= 7 {
        let before = REPORTS.each_ref().map(|r| r.ipis.load(Acquire));
        for i in 0..if mode == 10 {
            4
        } else if mode == 8 {
            3
        } else {
            2
        } {
            while RESULTS[i].load(Acquire) == 0 {
                assert!(time::monotonic_ns() < deadline, "job timeout");
            }
            assert_eq!(RESULTS[i].load(Acquire), 1);
        }
        assert_eq!(
            GRAPH.effective(BASE.load(Acquire)),
            Graph::new().effective(BASE.load(Acquire))
        );
        for cpu in 1..MAX_CPUS {
            if REPORTS[cpu].role.load(Acquire) > 1 {
                assert_eq!(before[cpu], 0);
                assert_eq!(REPORTS[cpu].ipis.load(Acquire), 0);
            }
        }
        if mode == 7 {
            uart::puts("smp: timeout overshoot ns max=");
            uart::put_u64_decimal(MAX_LATE.load(Acquire));
            uart::puts(
                "
",
            );
        }
        if mode == 10 {
            for i in 0..2 {
                assert_eq!(RECEIVED[i].load(Acquire), 512);
                assert!(TICKS[i + 2].load(Acquire) > 0);
            }
        }
        uart::puts(match mode {
            7 => "smp: contract OK\n",
            8 => "smp: donation OK\n",
            9 => "smp: cycle OK\n",
            _ => "smp: load OK\n",
        });
        return;
    }
    for i in 0..if mode == 4 { 4 } else { 2 } {
        while RESULTS[i].load(Acquire) == 0 {
            assert!(time::monotonic_ns() < deadline, "EL0 pair timeout");
            core::hint::spin_loop();
        }
        let expected = if i == 1 && DEMO.load(Acquire) == 2 {
            2
        } else {
            1
        };
        if RESULTS[i].load(Acquire) != expected {
            uart::puts("unexpected task result ");
            uart::put_u64_decimal(i as u64);
            uart::puts("\n");
        }
        assert_eq!(RESULTS[i].load(Acquire), expected);
        assert_eq!(RECEIVED[i].load(Acquire), if mode == 6 { 1 } else { 1000 });
    }
    uart::puts("smp: EL0 blocks=");
    uart::put_u64_decimal(BLOCKS.load(Acquire));
    uart::puts("\n");
    uart::puts(match mode {
        4 => "smp: EL0 quad verified rounds=2000\n",
        5 => "smp: EL0 same CPU verified rounds=1000\n",
        6 => "smp: EL0 peer exit verified\n",
        _ => "smp: EL0 CPU1 d <-> CPU2 k: pi rounds=1000\n",
    });
    if DEMO.load(Acquire) == 2 {
        uart::puts("smp: CPU2 RX fault contained\n");
    }
}

// Numeric, read-only view for the synchronous boot shell. No peer handles.
pub(crate) fn shell_metric(key: u64, cpu: u64) -> u64 {
    let id = cpu as usize;
    match key {
        0 => {
            1 + REPORTS
                .iter()
                .skip(1)
                .filter(|r| r.role.load(Acquire) != 0)
                .count() as u64
        }
        1 => REPORTS.get(id).map_or(0, |r| r.role.load(Acquire) as u64),
        2 => crate::ram::free() as u64,
        3 => kernel::hal::ram_bytes() as u64,
        4 => stats::query(cpu, Some(kernel::bsp::PPI_ARCH_TIMER as u64))
            .map_or(u64::MAX, |row| row[2]),
        5 => dynamic::contexts(),
        #[cfg(board = "qemu_virt")]
        6 => dynamic::driver::leases(),
        #[cfg(board = "rpi4")]
        6 => 0,
        7..=15 => bare::metric(key, id),
        _ => u64::MAX,
    }
}
