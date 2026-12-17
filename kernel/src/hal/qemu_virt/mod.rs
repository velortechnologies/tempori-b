//! QEMU `virt` (`-M virt,gic-version=3`): GICv3 distributor + redistributors, PL011 @ `0x0900_0000`.
//!
//! MMU identity-map region sizes / RAM anchor live here with MMIO bases — single source of truth
//! (`rtos/meetings/mmu-a` / Ferrum: no duplicate constants across the crate).

pub const PL011_BASE: u64 = 0x0900_0000;
pub const GICD_BASE: u64 = 0x0800_0000;
pub const GICR_BASE: u64 = 0x080A_0000;
pub const GICR_SGI_OFFSET: u64 = 0x1_0000;
pub const PPI_ARCH_TIMER: u32 = 30;
/// Linked load address for `-kernel` on `virt` (guest DTB must sit below the image in RAM).
pub const KERNEL_LINK_ADDR: u64 = 0x4010_0000;
/// RAM base / DTB anchor for bare-metal `-kernel` (same value as [`crate::QEMU_VIRT_DTB_RAM_BASE`]).
pub const DTB_RAM_BASE: u64 = crate::QEMU_VIRT_DTB_RAM_BASE;
/// One PL011 page (4 KiB) covers all used PL011 registers for this kernel.
pub const PL011_SIZE: u64 = 4096;
/// Distributor + one redistributor bank fit in one 2 MiB device slot for `virt`.
pub const GIC_MMIO_SIZE: u64 = 2 * 1024 * 1024;
/// UART 2 MiB slot (aligned block used by the stage-1 mapper).
pub const UART_SLOT_SIZE: u64 = 2 * 1024 * 1024;
/// Low PCI ECAM (`highmem-ecam=off`) — bus 0 fits in the first 2 MiB slot.
pub const PCI_ECAM_BASE: u64 = 0x3f00_0000;
/// PCI MMIO window start (qemu-xhci BAR0 assignment target).
pub const PCI_MMIO_BASE: u64 = 0x1000_0000;
/// Flat RAM carve-out from [`DTB_RAM_BASE`] for DTB, image, `.bss`, stacks, and the page-table pool.
pub const RAM_IDENTITY_SIZE: u64 = 16 * 1024 * 1024;
static RAM_BYTES: core::sync::atomic::AtomicU64 =
    core::sync::atomic::AtomicU64::new(RAM_IDENTITY_SIZE);
pub fn ram_bytes() -> u64 {
    RAM_BYTES.load(core::sync::atomic::Ordering::Acquire)
}
/// PL011 reference clock implied by `IBRD=1`, `FBRD=0` @ 115200 on this target (see `uart.rs`).
pub const UART_IBRD: u32 = 1;
pub const UART_FBRD: u32 = 0;

#[cfg(all(target_os = "none", not(test)))]
pub mod aspace;
#[cfg(all(target_os = "none", not(test)))]
pub mod gic;
#[cfg(all(target_os = "none", not(test)))]
pub mod mmu;
#[cfg(all(target_os = "none", not(test), feature = "smp"))]
pub mod pci;
pub mod uart;
