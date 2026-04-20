//! Raw boot + vector table (aarch64). Kept out of `lib.rs` so `cargo test` on the host never assembles it.

core::arch::global_asm!(include_str!("boot.s"));

core::arch::global_asm!(include_str!("vectors.s"));
core::arch::global_asm!(include_str!("switch.s"));
