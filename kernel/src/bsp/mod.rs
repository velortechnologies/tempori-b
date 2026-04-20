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
