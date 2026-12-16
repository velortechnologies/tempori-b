//! Hardkernel ODROID-N2+ (G12B), using the UART set up by the previous boot stage.
pub const GICD_BASE: u64 = 0xffc0_1000;
pub const GICC_BASE: u64 = 0xffc0_2000;
pub const PPI_ARCH_TIMER: u32 = 30;
pub const KERNEL_LINK_ADDR: u64 = 0x1a80000;
#[cfg(all(target_os = "none", not(test)))]
#[path = "../rpi5/gic.rs"]
pub mod gic;
pub mod uart;
