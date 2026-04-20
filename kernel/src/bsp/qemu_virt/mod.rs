//! QEMU `virt` (`-M virt,gic-version=3`): GICv3 distributor + redistributors, PL011 @ `0x0900_0000`.

pub const PL011_BASE: u64 = 0x0900_0000;
pub const GICD_BASE: u64 = 0x0800_0000;
pub const GICR_BASE: u64 = 0x080A_0000;
pub const GICR_SGI_OFFSET: u64 = 0x1_0000;
pub const PPI_ARCH_TIMER: u32 = 30;
/// Linked load address for `-kernel` on `virt` (guest DTB must sit below the image in RAM).
pub const KERNEL_LINK_ADDR: u64 = 0x4010_0000;
/// PL011 reference clock implied by `IBRD=1`, `FBRD=0` @ 115200 on this target (see `uart.rs`).
pub const UART_IBRD: u32 = 1;
pub const UART_FBRD: u32 = 0;

pub mod gic;
pub mod uart;
