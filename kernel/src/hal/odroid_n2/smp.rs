//! Fixed ODROID N2+ bring-up; PSCI SMC, no hotplug. Secondary emits early UART markers before CPU0 reports.
use crate::{intr_count, sched, time};
use core::{
    arch::{asm, global_asm},
    sync::atomic::{
        AtomicU64,
        Ordering::{Acquire, Release},
    },
};
use kernel::{
    bsp::{gic, uart},
    topology::Role,
};
const IDS: [u64; 6] = [0, 1, 0x100, 0x101, 0x102, 0x103];
// 39-bit VA, 4 KiB granule. Low gigabyte normal inner-shareable;
// top gigabyte device (AO UART + GIC). No userspace in this probe.
#[repr(align(4096))]
struct Root([u64; 512]);
static ROOT: Root = Root({
    let mut a = [0; 512];
    a[0] = 0x701;
    a[3] = (3 << 30) | 0x405 | (3 << 53);
    a
});
pub unsafe fn activate() {
    unsafe {
        asm!("dsb sy","msr mair_el1, {mair}","msr tcr_el1, {tcr}","isb","msr ttbr0_el1, {root}","isb","tlbi vmalle1","dsb sy","isb","mrs x9,sctlr_el1","orr x9,x9,#1","orr x9,x9,#4","orr x9,x9,#4096","msr sctlr_el1,x9","isb",mair=in(reg)255u64,tcr=in(reg)0x803519u64,root=in(reg)ROOT.0.as_ptr(),out("x9") _,options(nostack));
    }
}
#[repr(C, align(4096))]
struct Stacks {
    boot: [u8; 16384],
    irq: [u8; 8192],
    job: [u8; 8192],
}
#[unsafe(no_mangle)]
static mut N2_STACKS: [Stacks; 5] = [const {
    Stacks {
        boot: [0; 16384],
        irq: [0; 8192],
        job: [0; 8192],
    }
}; 5];
static GO: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
static STAGE: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
static LIVE: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
global_asm!(
    r#"
.section .text.n2,"ax"
.balign 16
.global n2_start
n2_start:
 msr daifset,#0xf
 movz x12,#0x3000
 movk x12,#0xff80,lsl #16
 mov w13,#0x5b
 str w13,[x12]
 dsb sy
 mrs x13,CurrentEL
 lsr x13,x13,#2
 add w13,w13,#48
 str w13,[x12]
 dsb sy
 mrs x9,CurrentEL
 cmp x9,#8
 b.ne 1f
 mov x9,#0x80000000
 msr hcr_el2,x9
 mov x9,#3
 msr cnthctl_el2,x9
 msr cntvoff_el2,xzr
 // Known MMU/cache-off EL1 state on a new PE.
 movz x9,#0x0800
 movk x9,#0x30d0,lsl #16
 msr sctlr_el1,x9
 msr cptr_el2,xzr
 mov x9,#0x3c5
 msr spsr_el2,x9
 adr x9,1f
 msr elr_el2,x9
 isb
 eret
1:
 msr spsel,#1
 mov w13,#0x5d
 str w13,[x12]
 dsb sy
 mrs x0,mpidr_el1
 and x0,x0,#0xffff
 cmp x0,#1
 b.eq 2f
 sub x0,x0,#256
 cmp x0,#3
 b.hi 3f
 add x0,x0,#2
2:
 ldr x9,=N2_STACKS
 sub x10,x0,#1
 add x9,x9,x10,lsl #15
 add sp,x9,#16384
 b n2_rust
3: wfe
 b 3b
"#
);
unsafe extern "C" {
    fn n2_start();
}
fn id() -> u64 {
    let n: u64;
    unsafe { asm!("mrs {},mpidr_el1",out(reg)n) }
    n & 0xff00ffffff
}
extern "C" fn worker(n: usize) -> ! {
    loop {
        if id() == IDS[n] {
            LIVE[n].store(intr_count::arch_timer_interrupt_count(), Release);
        }
        sched::sleep_for_ns(10_000_000);
    }
}
#[unsafe(no_mangle)]
extern "C" fn n2_rust(n: usize) -> ! {
    unsafe {
        activate();
        uart::putb(b'M');
        STAGE[n].store(1, Release);
        if id() != IDS[n] {
            loop {
                core::hint::spin_loop()
            }
        }
        let s = core::ptr::addr_of_mut!(N2_STACKS[n - 1]);
        sched::bind(n, core::ptr::addr_of_mut!((*s).irq) as usize + 8192);
        asm!("msr vbar_el1, {}","isb",in(reg)core::ptr::addr_of!(crate::vectors));
        sched::init_idle();
        while GO[n].load(Acquire) < 1 {
            core::hint::spin_loop();
        }
        gic::init_local();
        STAGE[n].store(2, Release);
        assert!(sched::install_job(
            Role::Shared,
            Some(n),
            core::ptr::addr_of_mut!((*s).job),
            worker
        ));
        while GO[n].load(Acquire) < 2 {
            core::hint::spin_loop();
        }
        crate::arch_timer::rearm();
        STAGE[n].store(3, Release);
        asm!("msr daifclr,#3", "isb");
        crate::native::yield_cpu();
        loop {
            asm!("wfi");
        }
    }
}
pub fn report() {
    let irq = intr_count::arch_timer_interrupt_count();
    uart::puts("n2: irq");
    uart::put_u64_decimal(irq);
    for v in &LIVE[1..] {
        uart::puts(" ");
        uart::put_u64_decimal(v.load(Acquire));
    }
    uart::puts("\n");
}
// CPU0 has DAIF masked. Start one PE at a time; no scheduler dependency.
pub fn start() {
    if id() != 0 {
        return;
    }
    for n in 1..6 {
        uart::puts("n2: before SMC CPU");
        uart::put_u64_decimal(n as u64);
        uart::puts("\n");
        let status: u64;
        unsafe {
            asm!("dsb sy","smc #0",inlateout("x0")0xc4000003u64=>status,inlateout("x1")IDS[n]=>_,inlateout("x2")n2_start as *const () as u64=>_,inlateout("x3")n as u64=>_,clobber_abi("C"),options(nostack));
        }
        uart::puts("n2: CPU_ON ");
        uart::put_u64_decimal(n as u64);
        uart::puts(" status=");
        uart::put_u64_decimal(status);
        uart::puts("\n");

        if status != 0 {
            return;
        }
        for phase in 1..=4 {
            let start = time::counter();
            let limit = time::freq() / 2;
            let mut spins = 0;
            while if phase == 4 {
                LIVE[n].load(Acquire) < 5
            } else {
                STAGE[n].load(Acquire) < phase
            } {
                spins += 1;
                if time::counter().wrapping_sub(start) > limit || spins > 50_000_000 {
                    uart::puts("n2: timeout phase=");
                    uart::put_u64_decimal(phase);
                    uart::puts("\n");
                    return;
                }
                core::hint::spin_loop();
            }
            uart::puts("n2: CPU");
            uart::put_u64_decimal(n as u64);
            uart::puts(" phase=");
            uart::put_u64_decimal(phase);
            uart::puts(" irq=");
            uart::put_u64_decimal(LIVE[n].load(Acquire));
            uart::puts("\n");
            if phase < 3 {
                GO[n].store(phase, Release);
            }
        }
    }
}
