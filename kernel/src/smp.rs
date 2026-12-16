//! Opt-in QEMU virt / Cortex-A72 two-PE bring-up. Not an SMP scheduler.
//! CPU1 never enters the single-CPU interrupt, scheduler, UART or broker paths.
use crate::time;
use core::arch::{asm, global_asm};
use core::sync::atomic::{
    AtomicU64,
    Ordering::{Acquire, Release},
};
use kernel::bsp::{mmu, uart};

const ROUNDS: u64 = 10000;
const CPU_ON: u64 = 0xc4000003; // PSCI 64, HVC conduit on this QEMU machine
static REQUEST: AtomicU64 = AtomicU64::new(0);
static REPLY: AtomicU64 = AtomicU64::new(0);
static ONLINE: AtomicU64 = AtomicU64::new(0);

global_asm!(
    r#"
.section .bss.cpu1,"aw",%nobits
.balign 4096
.space 16384
cpu1_stack_top:
.section .text.cpu1,"ax"
.balign 16
.global secondary_start
secondary_start:
    msr daifset, #0xf
    msr spsel, #1
    ldr x9, =cpu1_stack_top
    mov sp, x9
    adr x9, cpu1_vectors
    msr vbar_el1, x9
    isb
    b secondary_rust
.balign 2048
cpu1_vectors:
.rept 16
    b cpu1_fault
    .balign 128
.endr
cpu1_fault:
    wfe
    b cpu1_fault
"#
);
unsafe extern "C" {
    fn secondary_start();
}
#[unsafe(no_mangle)]
extern "C" fn secondary_rust(root: u64) -> ! {
    // CPU_ON passes the boot CPU's completed table root as context in x0.
    unsafe {
        mmu::activate_identity(root);
    }
    let id: u64;
    let el: u64;
    unsafe {
        asm!("mrs {}, mpidr_el1","mrs {}, CurrentEL",out(reg) id,out(reg) el,options(nostack,nomem));
    }
    if id & 0x00ff_00ff_ffff == 1 && el == 4 {
        ONLINE.store(1, Release);
        for n in 1..=ROUNDS {
            while REQUEST.load(Acquire) != n {
                core::hint::spin_loop();
            }
            REPLY.store(!n, Release);
        }
    }
    loop {
        unsafe {
            asm!("wfe", options(nostack, nomem));
        }
    }
}

fn wait(word: &AtomicU64, value: u64, deadline: u64) -> bool {
    while word.load(Acquire) != value {
        if time::monotonic_ns() >= deadline {
            return false;
        }
        core::hint::spin_loop();
    }
    true
}

pub fn probe() {
    let status: u64;
    let root = mmu::default_kernel_ttbr0();
    unsafe {
        asm!(
            "dsb sy", "hvc #0",
            inlateout("x0") CPU_ON => status,
            inlateout("x1") 1u64 => _,
            inlateout("x2") secondary_start as *const () as u64 => _,
            inlateout("x3") root => _,
            clobber_abi("C"), options(nostack)
        );
    }
    if status != 0 {
        uart::puts("smp: CPU_ON failed\n");
        return;
    }
    let deadline = time::monotonic_ns().saturating_add(5_000_000_000);
    if !wait(&ONLINE, 1, deadline) {
        uart::puts("smp: CPU1 timeout\n");
        return;
    }
    uart::puts("smp: CPU1 online EL1\n");
    for n in 1..=ROUNDS {
        REQUEST.store(n, Release);
        if !wait(&REPLY, !n, deadline) {
            uart::puts("smp: reply timeout\n");
            return;
        }
    }
    uart::puts("smp: verified round trips=");
    uart::put_u64_decimal(ROUNDS);
    uart::puts("\n");
}
