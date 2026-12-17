//! Board-specific constants and drivers: MMIO bases, PL011, GIC.
//!
//! `build.rs` sets exactly one `cfg(board = "...")` from `RTOS_BOARD` (default `qemu-virt`).

#[cfg(any(
    board = "qemu_virt",
    board = "rpi4",
    board = "rpi5",
    board = "rpi_zero2w"
))]
mod pl011;

#[cfg(board = "qemu_virt")]
pub mod qemu_virt;
#[cfg(board = "qemu_virt")]
pub use qemu_virt::*;

#[cfg(board = "rpi5")]
pub mod rpi5;
#[cfg(board = "rpi5")]
pub use rpi5::*;

/// EL1 identity MMU (`virt` / Pi4 / Zero 2 W). No-op on Pi 5, host `cargo test`, or non-bare-metal.
#[cfg(all(
    any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
    target_os = "none",
    not(test)
))]
#[inline]
pub unsafe fn init_mmu_el1_identity() {
    unsafe {
        mmu::init_identity_el1();
    }
}

#[cfg(not(all(
    any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
    target_os = "none",
    not(test)
)))]
#[inline]
pub unsafe fn init_mmu_el1_identity() {}

/// Physical `TTBR0` root to install on the next context switch. `override_root==0` uses the
/// post–`init_identity_el1` default L1. Returns `0` to mean **skip** `TTBR0` write + TLB
/// (Pi 5 and host tests).
#[inline]
pub fn sched_resolved_ttbr0(override_root: u64) -> u64 {
    #[cfg(all(
        any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
        target_os = "none",
        not(test)
    ))]
    {
        if override_root == 0 {
            return mmu::default_kernel_ttbr0();
        }
        return override_root;
    }
    #[cfg(not(all(
        any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
        target_os = "none",
        not(test)
    )))]
    {
        let _ = override_root;
        0u64
    }
}

#[cfg(board = "odroid_n2")]
pub mod odroid_n2;
#[cfg(board = "odroid_n2")]
pub use odroid_n2::*;

#[cfg(board = "rpi4")]
pub mod rpi4;
#[cfg(board = "rpi4")]
pub use rpi4::*;

#[cfg(board = "rpi_zero2w")]
pub mod rpi_zero2w;
#[cfg(board = "rpi_zero2w")]
pub use rpi_zero2w::*;
