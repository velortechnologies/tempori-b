//! Fixed cmod3 bring-up; PSCI SMC, no hotplug. Only CPU0 prints.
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
static STAGE: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
static LIVE: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
global_asm!(
    r#"
.section .text.n2,"ax"
.balign 16
.global n2_start
n2_start:
 msr daifset,#0xf
 mrs x9,CurrentEL
 cmp x9,#8
 b.ne 1f
 mov x9,#0x80000000
 msr hcr_el2,x9
 mov x9,#3
 msr cnthctl_el2,x9
 msr cntvoff_el2,xzr
 mov x9,#0x3c5
 msr spsr_el2,x9
 adr x9,1f
 msr elr_el2,x9
 isb
 eret
1:
 msr spsel,#1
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
        gic::init_local();
        STAGE[n].store(2, Release);
        assert!(sched::install_job(
            Role::Shared,
            Some(n),
            core::ptr::addr_of_mut!((*s).job),
            worker
        ));
        crate::arch_timer::rearm();
        STAGE[n].store(3, Release);
        asm!("msr daifclr,#3", "isb");
        loop {
            asm!("wfi");
        }
    }
}
pub struct Probe {
    start: u64,
    last: u64,
    cycles: u32,
    next: usize,
}
impl Probe {
    pub fn new() -> Self {
        Self {
            start: time::monotonic_ns(),
            last: 0,
            cycles: 0,
            next: 1,
        }
    }
    pub fn step(&mut self) {
        let irq = intr_count::arch_timer_interrupt_count();
        uart::puts("n2: irq");
        uart::put_u64_decimal(irq);
        for v in &LIVE[1..] {
            uart::puts(" ");
            uart::put_u64_decimal(v.load(Acquire));
        }
        uart::puts("\n");
        if irq <= self.last {
            self.start = time::monotonic_ns();
            self.cycles = 0;
        }
        self.last = irq;
        self.cycles += 1;
        if self.cycles < 61
            || time::monotonic_ns() - self.start < 60_000_000_000
            || self.next >= 6
            || id() != 0
        {
            return;
        }
        let n = self.next;
        if n > 1 && LIVE[n - 1].load(Acquire) < 3 {
            return;
        }
        uart::puts("n2: before SMC CPU");
        uart::put_u64_decimal(n as u64);
        uart::puts("\n");
        let status: u64;
        unsafe {
            asm!("msr daifset,#3","dsb sy","smc #0","msr daifclr,#3",inlateout("x0")0xc4000003u64=>status,inlateout("x1")IDS[n]=>_,inlateout("x2")n2_start as *const () as u64=>_,inlateout("x3")n as u64=>_,clobber_abi("C"),options(nostack));
        }
        uart::puts("n2: CPU_ON ");
        uart::put_u64_decimal(n as u64);
        uart::puts(" status=");
        uart::put_u64_decimal(status);
        uart::puts("\n");
        let until = time::monotonic_ns() + 500_000_000;
        while time::monotonic_ns() < until && LIVE[n].load(Acquire) < 5 {
            core::hint::spin_loop();
        }
        uart::puts("n2: stage=");
        uart::put_u64_decimal(STAGE[n].load(Acquire));
        uart::puts(" worker irq=");
        uart::put_u64_decimal(LIVE[n].load(Acquire));
        uart::puts("\n");
        self.next = if status == 0 && LIVE[n].load(Acquire) >= 5 {
            n + 1
        } else {
            6
        };
    }
}
