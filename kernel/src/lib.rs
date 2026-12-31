//! Host-visible constants, boot-args parsing, and tiny FDT `bootargs` extraction for `cargo test`.
//! EL1/device bring-up for the `kernel` binary lives in `main.rs`.

#![cfg_attr(not(test), no_std)]

pub mod async_log;
mod boot_params;
pub mod hal;
pub use hal as bsp;
pub mod edf;
mod elf_aarch64;
pub use elf_aarch64::{IMAGE_BASE, Program, STACK_TOP, program, program_for_stack};
mod fdt;
pub use fdt::{
    DmaRange, IntxMap, PciHost, VirtRam, dma_range, pci_host, pci_intx_map, pci_intx_spi, virt_ram,
};
#[cfg(any(test, feature = "smp"))]
pub mod bridge;
#[cfg(any(test, feature = "smp"))]
pub mod caps;
pub mod ipc;
#[cfg(any(test, feature = "smp"))]
pub mod job_policy;
#[cfg(any(test, feature = "smp"))]
pub mod mail;
pub mod memory;
mod mmio;
pub mod phys;
pub mod ramfs;
mod tar_ustar;
#[cfg(test)]
#[allow(dead_code)]
mod time;
pub mod topology;
pub mod usermode1;

use core::sync::atomic::{AtomicU8, Ordering};

pub use boot_params::{BootArgsParse, BootMode, parse_boot_mode_from_bootargs};

/// RT-4 / Pi lab: boot modes whose measured timing path must not use idle `svc #26, x8=2` polling and may
/// use pure one-shot `CNTP_CVAL` rearm.
#[inline]
pub fn pi_rt_measurement_boot(mode: BootMode) -> bool {
    matches!(
        mode,
        BootMode::TestIrqLatency
            | BootMode::TestIpc
            | BootMode::TestHardRealtimeSmoke
            | BootMode::TestHardRealtime
            | BootMode::TestHardRealtimeIpc
    )
}
#[cfg(any(board = "odroid_n2", board = "rpi4"))]
pub use bsp::{GICC_BASE, GICD_BASE, KERNEL_LINK_ADDR, PPI_ARCH_TIMER};
#[cfg(board = "rpi5")]
pub use bsp::{
    GICC_BASE, UART_FBRD_CLOCK48, UART_FBRD_CLOCK50, UART_IBRD_CLOCK48, UART_IBRD_CLOCK50,
};
#[cfg(not(any(board = "odroid_n2", board = "rpi4")))]
pub use bsp::{
    GICD_BASE, GICR_BASE, GICR_SGI_OFFSET, KERNEL_LINK_ADDR, PL011_BASE, PPI_ARCH_TIMER, UART_FBRD,
    UART_IBRD,
};

/// Last-resort UART target when FDT enumeration returns no PL011 bases (real DT `reg` layout vs minimal parser).
#[cfg(all(board = "rpi5", feature = "pi5-probe"))]
pub fn pi5_probe_pl011_fallback_candidate() -> fdt::UartCandidate {
    fdt::UartCandidate::probe_fallback_pl011(PL011_BASE)
}
pub use fdt::{
    QEMU_VIRT_DTB_RAM_BASE, chosen_linux_initrd_bounds, chosen_stdout_resolved_path,
    copy_chosen_bootargs, copy_chosen_stdout_path, dtb_as_slice, fdt_at_hex_addr,
};
#[cfg(feature = "pi5-probe")]
pub use fdt::{
    UartCandidate, enumerate_uart_probe_targets, enumerate_uart_probe_targets_dtb,
    pl011_divisors_115200,
};

static KERNEL_BOOT_MODE: AtomicU8 = AtomicU8::new(0);

/// EL2 GICv3 system-register enable is valid on QEMU `virt`, not on Pi 5's GIC-400 path.
#[unsafe(no_mangle)]
#[cfg(board = "qemu_virt")]
pub static BOOT_ASM_EL2_GICV3_SRE_ENABLE: u64 = 1;
#[unsafe(no_mangle)]
#[cfg(any(
    board = "rpi4",
    board = "rpi5",
    board = "odroid_n2",
    board = "rpi_zero2w"
))]
pub static BOOT_ASM_EL2_GICV3_SRE_ENABLE: u64 = 0;

/// Pi 5 early boot: clear `SCTLR_ELx.M|C` (MMU + D-cache off), `ic iallu(is)` + `isb`, `dsb sy` after
/// early PL011 stores — post-relocation MMIO / handoff hardening (`pi-2` / Logis cliff). QEMU: `0` (no-op).
#[unsafe(no_mangle)]
#[cfg(board = "qemu_virt")]
pub static BOOT_ASM_DCACHE_OFF_FOR_MMIO: u64 = 0;
#[unsafe(no_mangle)]
#[cfg(any(
    board = "rpi4",
    board = "rpi5",
    board = "odroid_n2",
    board = "rpi_zero2w"
))]
pub static BOOT_ASM_DCACHE_OFF_FOR_MMIO: u64 = 1;

/// RP1 `io_bank0` FUNCSEL for GPIO14/15 → UART before first PL011 byte (`boot.s`). QEMU: off.
#[unsafe(no_mangle)]
#[cfg(board = "qemu_virt")]
pub static BOOT_ASM_RP1_GPIO_MUX_ENABLE: u64 = 0;
#[unsafe(no_mangle)]
/// Firmware + `enable_uart=1` leave pins correct; probe skipped this mux (`pi-c` silence suspect).
#[cfg(any(
    board = "rpi4",
    board = "rpi5",
    board = "odroid_n2",
    board = "rpi_zero2w"
))]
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
        1 => BootMode::TestTimer,
        2 => BootMode::TestScheduler,
        3 => BootMode::TestIpc,
        4 => BootMode::TestMmuFault,
        5 => BootMode::TestHardRealtimeSmoke,
        6 => BootMode::TestHardRealtime,
        7 => BootMode::TestHardRealtimeIpc,
        8 => BootMode::TestIrqLatency,
        9 => BootMode::TestMmuB,
        _ => BootMode::Regular,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(board = "qemu_virt")]
    fn memory_map_matches_virt_dt() {
        assert_eq!(PL011_BASE, 0x0900_0000);
        assert_eq!(GICD_BASE, 0x0800_0000);
        assert_eq!(GICR_BASE, 0x080A_0000);
        assert_eq!(PPI_ARCH_TIMER, 30);
        assert_eq!(KERNEL_LINK_ADDR, 0x4010_0000);
        assert_eq!(UART_IBRD, 1);
        assert_eq!(UART_FBRD, 0);
        assert_eq!(crate::bsp::DTB_RAM_BASE, crate::QEMU_VIRT_DTB_RAM_BASE);
    }

    #[test]
    fn pi_rt_measurement_boot_modes() {
        assert!(pi_rt_measurement_boot(BootMode::TestIpc));
        assert!(pi_rt_measurement_boot(BootMode::TestIrqLatency));
        assert!(!pi_rt_measurement_boot(BootMode::Regular));
        assert!(!pi_rt_measurement_boot(BootMode::TestScheduler));
    }

    #[test]
    #[cfg(board = "rpi5")]
    fn memory_map_matches_bcm2712_dtsi() {
        assert_eq!(PL011_BASE, 0x1c00030000);
        assert_eq!(GICD_BASE, 0x107fff9000);
        assert_eq!(GICC_BASE, 0x107fffa000);
        assert_eq!(GICR_BASE, 0x107fffc000);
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

pub mod runqueue;
/// DWC2 lease catalogue helpers (Zero smoke today; EL0 bind later).
pub mod usb_dwc2;

#[cfg(any(
    test,
    all(
        feature = "smp",
        any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w")
    )
))]
pub mod accounting;

#[cfg(any(
    test,
    all(
        feature = "smp",
        any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w")
    )
))]
pub mod driver_policy;

#[cfg(any(test, all(feature = "smp", board = "rpi_zero2w")))]
pub mod armctrl;
pub use fdt::controller;
