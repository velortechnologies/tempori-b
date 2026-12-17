#![no_std]
#![no_main]
#![cfg_attr(feature = "pi5-probe", allow(dead_code, unused_imports))]

#[cfg(all(feature = "pi5-probe", not(board = "rpi5")))]
compile_error!("pi5-probe requires RTOS_BOARD=rpi5 (bare-metal PL011 probe, not QEMU virt).");

extern crate alloc;
mod arch_timer;
mod asm;
#[cfg(all(board = "odroid_n2", feature = "smp"))]
#[path = "hal/odroid_n2/smp.rs"]
mod board_smp;
#[cfg(all(
    any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
    feature = "smp"
))]
mod bootstrap;
#[cfg(any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"))]
mod el0;
#[cfg(feature = "rt-bench")]
mod hard_realtime;
mod heap;
mod intr_count;
mod irq_latency;
mod logging;
mod native;
#[cfg(all(
    any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
    feature = "smp"
))]
mod primary;
#[cfg(any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"))]
mod ram;
mod sched;
#[cfg(all(
    any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
    feature = "smp"
))]
mod secondary;
#[cfg(board = "qemu_virt")]
mod smp;
#[cfg(any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"))]
mod space;
mod time;

use core::arch::asm;
use core::mem::size_of;
use core::ptr::{addr_of, addr_of_mut};

use kernel::{
    BootMode, PPI_ARCH_TIMER, copy_chosen_bootargs, parse_boot_mode_from_bootargs,
    set_kernel_boot_mode,
};

/// Figlet `-f speed` "Nucleus paratus" from the forge scroll (`rtos/meetings/params` — Tabularium path; project **Temporis**), baked in at compile time.
const NUCLEUS_PARATUS_ASCII: &str = include_str!("../res/nucleus_banner.txt");

/// EL1 IRQ stack frame built in `vectors.s` (`sub sp, #272`): GPRs `x0..=x30`, `ELR_EL1`, `SPSR_EL1`, then SP_EL0.
#[repr(C)]
pub struct El1IrqFrame {
    pub(crate) gpr: [u64; 31],
    pub(crate) elr_el1: u64,
    pub(crate) spsr_el1: u64,
    pub(crate) sp_el0: u64,
}

const _: () = assert!(size_of::<El1IrqFrame>() == 272);

// Stage 0+: vectors.s saves GPRs x0–x30, ELR_EL1, SPSR_EL1. FP/SIMD out of scope — see docs/stage-0.md.
unsafe extern "C" {
    static mut __bss_start: u8;
    static mut __bss_end: u8;
    static vectors: u8;
}

/// Zero the BSS segment before Rust static initializers are assumed valid.
///
/// # Safety
/// Must run exactly once at boot with `__bss_start` <= `__bss_end` and both in RAM.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boot_zero_bss() {
    let start = addr_of_mut!(__bss_start);
    let end = addr_of_mut!(__bss_end);
    // SAFETY: linker places `__bss_start`..`__bss_end` in RAM; range is non-overlapping with .data.
    let n = usize::try_from(unsafe { end.offset_from(start) }).unwrap_or(0);
    if n > 0 {
        unsafe {
            core::ptr::write_bytes(start, 0, n);
        }
    }
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        unsafe {
            asm!("wfi", options(nomem, nostack));
        }
    }
}

#[path = "primary/interrupts.rs"]
mod interrupts;

#[allow(clippy::not_unsafe_ptr_arg_deref)]
#[unsafe(no_mangle)]
pub extern "C" fn kernel_rust_entry(dtb: *const u8) -> ! {
    unsafe extern "C" {
        static __irq_stack_top: u8;
    }
    unsafe {
        sched::bind(0, addr_of!(__irq_stack_top) as usize);
    }
    let vbar = addr_of!(vectors) as u64;
    unsafe {
        asm!("msr VBAR_EL1, {0}", in(reg) vbar, options(nomem, nostack));
        asm!("isb", options(nomem, nostack));
    }

    primary_boot::run(dtb)
}

#[path = "primary/boot.rs"]
mod primary_boot;

#[cfg(all(
    any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
    feature = "smp"
))]
fn prepare_domains(
    plan: &kernel::topology::Plan,
    boot_mode: BootMode,
    dtb: *const u8,
    bootargs: &[u8],
) {
    if plan.roles.contains(&kernel::topology::Role::Bare) {
        assert!(boot_mode == BootMode::Regular);
        unsafe {
            kernel::usermode1::probe_usermode1_from_dtb(dtb, |_, fs| {
                secondary::prepare(plan, bootargs, fs);
            });
        }
    }
    primary_boot::prepare_jobs(plan, boot_mode, dtb, bootargs);
    bootstrap::start(plan);
}
