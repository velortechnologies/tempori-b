//! Shared PE bring-up: firmware spin table or PSCI. No job dispatch on bare PEs.
use crate::{primary, secondary, time};
use core::{
    arch::{asm, global_asm},
    sync::atomic::{AtomicU64, Ordering::Acquire},
};
use kernel::{
    bsp::{mmu, uart},
    topology::{MAX_CPUS, Plan, Role},
};
pub(crate) static ONLINE: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
#[repr(C, align(128))]
pub(crate) struct Stacks {
    boot: [u8; 16384],
    pub(crate) irq: [u8; 8192],
    pub(crate) jobs: [[u8; 8192]; 2],
}
#[unsafe(no_mangle)]
pub(crate) static mut PE_STACKS: [Stacks; MAX_CPUS - 1] = [const {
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
        if secondary::assigned(id) {
            secondary::enter(id, &ONLINE[id])
        }
    }
    primary::enter(id)
}
pub(crate) fn park() -> ! {
    loop {
        unsafe { asm!("wfe", options(nostack)) }
    }
}

#[cfg(any(board = "rpi4", board = "rpi_zero2w"))]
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
#[cfg(any(board = "rpi4", board = "rpi_zero2w"))]
unsafe extern "C" {
    fn pi4_pe();
}
pub fn start(plan: &Plan) {
    #[cfg(any(board = "rpi4", board = "rpi_zero2w"))]
    assert!(plan.count <= 4);
    for id in 1..plan.count {
        primary::record_role(
            id,
            match plan.roles[id] {
                Role::Shared => 1,
                Role::Isolated => 2,
                Role::Dedicated => 3,
                Role::Bare => 4,
            },
        );
        #[cfg(any(board = "rpi4", board = "rpi_zero2w"))]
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
    primary::verify(plan);
}
