//! Raw boot + vector table (aarch64). Kept out of `lib.rs` so `cargo test` on the host never assembles it.

#[cfg(board = "odroid_n2")]
core::arch::global_asm!(".equ ODROID_IMAGE, 1", include_str!("boot.s"));
#[cfg(not(board = "odroid_n2"))]
core::arch::global_asm!(include_str!("boot.s"));

core::arch::global_asm!(include_str!("vectors.s"));
core::arch::global_asm!(include_str!("switch.s"));

#[cfg(any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"))]
core::arch::global_asm!(include_str!("el0.s"));
#[cfg(not(any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w")))]
core::arch::global_asm!(".section .text", "el0_sync_vector: b el0_sync_vector");
