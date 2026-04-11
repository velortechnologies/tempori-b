//! Host-visible constants, boot-args parsing, and tiny FDT `bootargs` extraction for `cargo test`.
//! EL1/device bring-up for the `kernel` binary lives in `main.rs`.

#![cfg_attr(not(test), no_std)]

mod boot_params;
mod bsp;
mod fdt;

use core::sync::atomic::{AtomicU8, Ordering};

pub use boot_params::{BootArgsParse, BootMode, parse_boot_mode_from_bootargs};
#[cfg(rtos_board = "rpi5")]
pub use bsp::{
    GICC_BASE, UART_FBRD_CLOCK48, UART_FBRD_CLOCK50, UART_IBRD_CLOCK48, UART_IBRD_CLOCK50,
};
pub use bsp::{
    GICD_BASE, GICR_BASE, GICR_SGI_OFFSET, KERNEL_LINK_ADDR, PL011_BASE, PPI_ARCH_TIMER, UART_FBRD,
    UART_IBRD,
};

/// Last-resort UART target when FDT enumeration returns no PL011 bases (real DT `reg` layout vs minimal parser).
#[cfg(all(rtos_board = "rpi5", feature = "pi5-probe"))]
pub fn pi5_probe_pl011_fallback_candidate() -> UartCandidate {
    UartCandidate::probe_fallback_pl011(PL011_BASE)
}
pub use fdt::{
    QEMU_VIRT_DTB_RAM_BASE, UartCandidate, chosen_stdout_resolved_path, copy_chosen_bootargs,
    copy_chosen_stdout_path, enumerate_uart_probe_targets, enumerate_uart_probe_targets_dtb,
    fdt_at_hex_addr, pl011_divisors_115200,
};

static KERNEL_BOOT_MODE: AtomicU8 = AtomicU8::new(0);

/// Boot-assembly early-byte gate: enabled only for Pi 5 bring-up so QEMU does not poke an uninitialized UART.
#[unsafe(no_mangle)]
#[cfg(rtos_board = "qemu_virt")]
pub static BOOT_ASM_EARLY_UART_ENABLE: u64 = 0;
#[unsafe(no_mangle)]
#[cfg(rtos_board = "rpi5")]
pub static BOOT_ASM_EARLY_UART_ENABLE: u64 = 1;

/// EL2 GICv3 system-register enable is valid on QEMU `virt`, not on Pi 5's GIC-400 path.
#[unsafe(no_mangle)]
#[cfg(rtos_board = "qemu_virt")]
pub static BOOT_ASM_EL2_GICV3_SRE_ENABLE: u64 = 1;
#[unsafe(no_mangle)]
#[cfg(rtos_board = "rpi5")]
pub static BOOT_ASM_EL2_GICV3_SRE_ENABLE: u64 = 0;

/// Pi 5 early boot: clear `SCTLR_ELx.M|C` (MMU + D-cache off), `ic iallu(is)` + `isb`, `dsb sy` after
/// early PL011 stores — post-relocation MMIO / handoff hardening (`pi-2` / Logis cliff). QEMU: `0` (no-op).
#[unsafe(no_mangle)]
#[cfg(rtos_board = "qemu_virt")]
pub static BOOT_ASM_DCACHE_OFF_FOR_MMIO: u64 = 0;
#[unsafe(no_mangle)]
#[cfg(rtos_board = "rpi5")]
pub static BOOT_ASM_DCACHE_OFF_FOR_MMIO: u64 = 1;

/// MMIO base used by the early boot-assembly byte on boards where it is enabled.
#[unsafe(no_mangle)]
pub static BOOT_ASM_EARLY_UART_BASE: u64 = PL011_BASE;

/// Temporary Pi 5-only diagnostic (`pi-3` / Ferrum): fan-out one byte each at RP1 PL011 and legacy
/// SoC PL011 (`0xfe201000`) before EL drop — delete once the silence zone is mapped.
#[unsafe(no_mangle)]
#[cfg(rtos_board = "qemu_virt")]
pub static BOOT_ASM_EARLY_FANOUT_ENABLE: u64 = 0;
#[unsafe(no_mangle)]
/// Legacy SoC half of fanout can trap before `!` (lab: `01R` then halt).
#[cfg(rtos_board = "rpi5")]
pub static BOOT_ASM_EARLY_FANOUT_ENABLE: u64 = 0;

#[unsafe(no_mangle)]
#[cfg(rtos_board = "qemu_virt")]
pub static BOOT_ASM_FANOUT0_BASE: u64 = 0;
#[unsafe(no_mangle)]
#[cfg(rtos_board = "rpi5")]
pub static BOOT_ASM_FANOUT0_BASE: u64 = 0x1c00030000;

#[unsafe(no_mangle)]
#[cfg(rtos_board = "qemu_virt")]
pub static BOOT_ASM_FANOUT1_BASE: u64 = 0;
#[unsafe(no_mangle)]
#[cfg(rtos_board = "rpi5")]
pub static BOOT_ASM_FANOUT1_BASE: u64 = 0xfe201000;

/// RP1 `io_bank0` FUNCSEL for GPIO14/15 → UART before first PL011 byte (`boot.s`). QEMU: off.
#[unsafe(no_mangle)]
#[cfg(rtos_board = "qemu_virt")]
pub static BOOT_ASM_RP1_GPIO_MUX_ENABLE: u64 = 0;
#[unsafe(no_mangle)]
/// Firmware + `enable_uart=1` leave pins correct; probe skipped this mux (`pi-c` silence suspect).
#[cfg(rtos_board = "rpi5")]
pub static BOOT_ASM_RP1_GPIO_MUX_ENABLE: u64 = 0;

#[inline]
fn mode_to_u8(m: BootMode) -> u8 {
    m as u8
}

/// Latched once at boot before the scheduler starts.
pub fn set_kernel_boot_mode(mode: BootMode) {
    KERNEL_BOOT_MODE.store(mode_to_u8(mode), Ordering::Relaxed);
}

/// Current boot mode (default [`BootMode::Regular`] until [`set_kernel_boot_mode`] runs).
pub fn kernel_boot_mode() -> BootMode {
    match KERNEL_BOOT_MODE.load(Ordering::Relaxed) {
        0 => BootMode::Regular,
        1 => BootMode::TestTimer,
        2 => BootMode::TestScheduler,
        _ => BootMode::Regular,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(rtos_board = "qemu_virt")]
    fn memory_map_matches_virt_dt() {
        assert_eq!(PL011_BASE, 0x0900_0000);
        assert_eq!(GICD_BASE, 0x0800_0000);
        assert_eq!(GICR_BASE, 0x080A_0000);
        assert_eq!(PPI_ARCH_TIMER, 30);
        assert_eq!(KERNEL_LINK_ADDR, 0x4010_0000);
        assert_eq!(UART_IBRD, 1);
        assert_eq!(UART_FBRD, 0);
    }

    #[test]
    #[cfg(rtos_board = "rpi5")]
    fn memory_map_matches_bcm2712_dtsi() {
        assert_eq!(PL011_BASE, 0x1c00030000);
        assert_eq!(GICD_BASE, 0x107fff9000);
        assert_eq!(GICC_BASE, 0x107fff7000);
        assert_eq!(KERNEL_LINK_ADDR, 0x80000);
        assert_eq!(UART_IBRD, 5);
        assert_eq!(UART_FBRD, 0);
        assert_eq!(UART_IBRD_CLOCK48, 26);
        assert_eq!(UART_FBRD_CLOCK48, 3);
        assert_eq!(UART_IBRD_CLOCK50, 27);
        assert_eq!(UART_FBRD_CLOCK50, 8);
        assert_eq!(PPI_ARCH_TIMER, 30);
    }
}
