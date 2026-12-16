//! QEMU virt only: dense Aff0 CPU IDs, PSCI via HVC, no hotplug.
use crate::{sched, time};
use core::arch::{asm, global_asm};
use core::sync::atomic::{
    AtomicU64,
    Ordering::{Acquire, Release},
};
use kernel::{
    bsp::{mmu, uart},
    topology::{MAX_CPUS, Plan},
};

static ONLINE: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
#[repr(C, align(128))]
struct Stacks {
    boot: [u8; 16384],
    irq: [u8; 8192],
}
#[unsafe(no_mangle)]
static mut PE_STACKS: [Stacks; MAX_CPUS - 1] = [const {
    Stacks {
        boot: [0; 16384],
        irq: [0; 8192],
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
    unsafe {
        sched::init_idle();
    }
    kernel::bsp::gic::init_local(id);
    crate::arch_timer::rearm();
    unsafe {
        asm!("msr daifclr, #3", "isb", options(nostack));
    }
    while crate::intr_count::arch_timer_interrupt_count() < 3 {
        unsafe {
            asm!("wfi", options(nostack));
        }
    }
    ONLINE[id].store(crate::intr_count::arch_timer_interrupt_count(), Release);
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
        uart::puts(" online timer_irqs=");
        uart::put_u64_decimal(ONLINE[id].load(Acquire));
        uart::puts("\n");
    }
}
