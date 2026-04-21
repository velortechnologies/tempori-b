//! Board-specific constants and drivers: MMIO bases, PL011, GIC.
//!
//! `build.rs` sets exactly one `cfg(board = "...")` from `RTOS_BOARD` (default `qemu-virt`).

#[cfg(any(board = "qemu_virt", board = "rpi5"))]
mod pl011;

#[cfg(board = "qemu_virt")]
mod qemu_virt;
#[cfg(board = "qemu_virt")]
pub use qemu_virt::*;

#[cfg(board = "rpi5")]
mod rpi5;
#[cfg(board = "rpi5")]
pub use rpi5::*;

/// EL1 identity MMU (`virt` only). No-op on Pi 5, host `cargo test`, or non-bare-metal targets.
#[cfg(all(board = "qemu_virt", target_os = "none", not(test)))]
#[inline]
pub unsafe fn init_mmu_el1_identity() {
    unsafe {
        qemu_virt::mmu::init_identity_el1();
    }
}

#[cfg(not(all(board = "qemu_virt", target_os = "none", not(test))))]
#[inline]
pub unsafe fn init_mmu_el1_identity() {}
