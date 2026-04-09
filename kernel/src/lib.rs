//! Host-visible constants and tiny pure checks for `cargo test`.
//! All EL1/device code lives in `main.rs` (aarch64 `kernel` binary only).

#![cfg_attr(not(test), no_std)]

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
/// Linked load address for `-kernel` on `virt`.
pub const KERNEL_LINK_ADDR: u64 = 0x4008_0000;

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
