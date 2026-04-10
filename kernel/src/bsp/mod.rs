//! Board-specific constants: MMIO bases, UART divisors, link anchor.
//!
//! `build.rs` sets exactly one `cfg(rtos_board = "...")` from `RTOS_BOARD` (default `qemu-virt`).

#[cfg(rtos_board = "qemu_virt")]
mod qemu_virt;
#[cfg(rtos_board = "qemu_virt")]
pub use qemu_virt::*;

#[cfg(rtos_board = "rpi5")]
mod rpi5;
#[cfg(rtos_board = "rpi5")]
pub use rpi5::*;
