//! BCM2711, low peripheral mapping, firmware-provided 48 MHz UART clock.
pub const GICD_BASE: u64 = 0xff84_1000;
pub const GICC_BASE: u64 = 0xff84_2000;
pub const PPI_ARCH_TIMER: u32 = 30;
pub const KERNEL_LINK_ADDR: u64 = 0x80000;
pub const PL011_BASE: u64 = 0xfe20_1000;
pub const UART_IBRD: u32 = 26;
pub const UART_FBRD: u32 = 3;
#[cfg(all(target_os = "none", not(test)))]
#[path = "../gic400.rs"]
pub mod gic;
#[path = "../qemu_virt/uart.rs"]
pub mod uart;
