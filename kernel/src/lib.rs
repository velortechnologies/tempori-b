//! Host-visible constants, boot-args parsing, and tiny FDT `bootargs` extraction for `cargo test`.
//! EL1/device bring-up for the `kernel` binary lives in `main.rs`.

#![cfg_attr(not(test), no_std)]

mod boot_params;
mod fdt;

use core::sync::atomic::{AtomicU8, Ordering};

pub use boot_params::{BootArgsParse, BootMode, parse_boot_mode_from_bootargs};
pub use fdt::{QEMU_VIRT_DTB_RAM_BASE, copy_chosen_bootargs};

/// PL011 UART (QEMU `virt`).
pub const PL011_BASE: u64 = 0x0900_0000;
/// GIC Distributor.
pub const GICD_BASE: u64 = 0x0800_0000;
/// First GIC redistributor (CPU0).
pub const GICR_BASE: u64 = 0x080A_0000;
/// SGI/PPI frame stride from each redistributor base.
pub const GICR_SGI_OFFSET: u64 = 0x1_0000;
/// Non-secure EL1 physical timer PPI (arch timer).
pub const PPI_ARCH_TIMER: u32 = 30;
/// Linked load address for `-kernel` on `virt` (must leave enough low RAM for the guest DTB).
pub const KERNEL_LINK_ADDR: u64 = 0x4010_0000;

static KERNEL_BOOT_MODE: AtomicU8 = AtomicU8::new(0);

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
    fn memory_map_matches_virt_dt() {
        assert_eq!(PL011_BASE, 0x0900_0000);
        assert_eq!(GICD_BASE, 0x0800_0000);
        assert_eq!(GICR_BASE, 0x080A_0000);
        assert_eq!(PPI_ARCH_TIMER, 30);
    }
}
