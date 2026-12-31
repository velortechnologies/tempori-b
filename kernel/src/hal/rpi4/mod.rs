//! BCM2711, low peripheral mapping, firmware-provided 48 MHz UART clock.
pub const GICD_BASE: u64 = 0xff84_1000;
pub const GICC_BASE: u64 = 0xff84_2000;
pub const PPI_ARCH_TIMER: u32 = 30;
pub const KERNEL_LINK_ADDR: u64 = 0x80000;
pub const PL011_BASE: u64 = 0xfe20_1000;
pub const GPIO_BASE: u64 = 0xfe20_0000;
pub const BSC1_BASE: u64 = 0xfe80_4000;
pub const UART_IBRD: u32 = 26;
pub const UART_FBRD: u32 = 3;
#[cfg(all(target_os = "none", not(test)))]
#[path = "../gic400.rs"]
pub mod gic;
#[path = "../qemu_virt/uart.rs"]
pub mod uart;

pub const DTB_RAM_BASE: u64 = 0;
pub const RAM_IDENTITY_SIZE: u64 = 32 << 20;
static RAM_BYTES: core::sync::atomic::AtomicU64 =
    core::sync::atomic::AtomicU64::new(RAM_IDENTITY_SIZE);
pub fn ram_bytes() -> u64 {
    RAM_BYTES.load(core::sync::atomic::Ordering::Acquire)
}
#[cfg(all(target_os = "none", not(test)))]
#[path = "../qemu_virt/aspace.rs"]
pub mod aspace;
#[cfg(all(target_os = "none", not(test)))]
#[path = "../qemu_virt/mmu.rs"]
pub mod mmu;
