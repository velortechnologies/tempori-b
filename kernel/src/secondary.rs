//! QEMU virt only: dense Aff0 CPU IDs, PSCI via HVC, no hotplug.
use crate::{sched, time};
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
    ipis: AtomicU64,
    role: core::sync::atomic::AtomicU8,
    checked: core::sync::atomic::AtomicBool,
    busy: AtomicU64,
    sleeper: AtomicU64,
}
static REPORTS: [Report; MAX_CPUS] = [const {
    Report {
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
        park()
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
                crate::native::sleep_until(time::monotonic_ns() + 10_000_000);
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
    kernel::bsp::gic::init_local(id);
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

pub fn start(plan: &Plan) {
    for id in 1..plan.count {
        REPORTS[id].role.store(
            match plan.roles[id] {
                Role::Shared => 1,
                Role::Isolated => 2,
                Role::Dedicated => 3,
            },
            Release,
        );
        let status: u64;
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
