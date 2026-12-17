//! Raspberry Pi Zero 2 W / QEMU `raspi3ap` (BCM283x / RP3A0).
//!
//! No GIC: peripheral IRQs use `bcm2835-ic`, CPU local IRQs (arch timer) use
//! `bcm2836-control` at [`LOCAL_BASE`]. The [`gic`] module keeps the existing
//! `bsp::gic::*` call sites working with that BCM model.
//!
//! EL0 / initrd: identity MMU + aspace reuse the QEMU `virt` tables with a
//! **unified GiB-0 L2** (RAM + `0x3f00_0000` peripherals share VA GiB 0). See
//! `docs/zero2w-el0.md`.

/// Low peripheral window (Pi 2/3 / Zero 2 W).
pub const PERIPH_BASE: u64 = 0x3f00_0000;
/// ARM local peripherals (bcm2836) — timers / per-core IRQ routing.
pub const LOCAL_BASE: u64 = 0x4000_0000;
/// PL011 UART0.
pub const PL011_BASE: u64 = PERIPH_BASE + 0x20_1000;
/// GPIO controller (for ALT0 mux on 14/15).
pub const GPIO_BASE: u64 = PERIPH_BASE + 0x20_0000;
/// Legacy ARMCTRL interrupt controller (GPU / device IRQs). Unused for timer-only bring-up.
pub const ARMCTRL_IC_BASE: u64 = PERIPH_BASE + 0x00_b200;

/// Placeholder so `lib.rs` board exports match `qemu_virt` / `rpi5` (no distributor).
pub const GICD_BASE: u64 = ARMCTRL_IC_BASE;
/// Unused on this board (no GICv3 redistributor).
pub const GICR_BASE: u64 = 0;
pub const GICR_SGI_OFFSET: u64 = 0;

/// ARM generic timer PPI numbering kept for `irq_dispatch_rust` (synthetic IAR).
pub const PPI_ARCH_TIMER: u32 = 30;
/// Firmware / QEMU `-kernel` load address (`kernel8.img`).
pub const KERNEL_LINK_ADDR: u64 = 0x80000;

/// QEMU `raspi3ap` PL011 clock-out is 48 MHz → 115200 baud.
pub const UART_IBRD: u32 = 26;
pub const UART_FBRD: u32 = 3;

/// Fixed guest RAM on `raspi3ap` / Zero 2 W.
pub const GUEST_RAM_BYTES: u64 = 512 << 20;

/// Physical RAM / DTB anchor (same as Pi 4 low mapping).
pub const DTB_RAM_BASE: u64 = 0;
/// Early identity carve-out before [`mmu::configure_ram`] extends to [`GUEST_RAM_BYTES`].
pub const RAM_IDENTITY_SIZE: u64 = 16 * 1024 * 1024;

/// Fixed PA for the EL0 initrd loader (`-device loader,…`) — see `docs/zero2w-el0.md`.
/// Layout: 8-byte LE ustar length, then uncompressed ustar bytes.
pub const ZERO_INITRD_LOAD: u64 = 0x1f00_0000;
/// Upper bound for the packed blob (header + ustar; host script must fit).
pub const ZERO_INITRD_MAX: u64 = 1024 * 1024;

static RAM_BYTES: core::sync::atomic::AtomicU64 =
    core::sync::atomic::AtomicU64::new(RAM_IDENTITY_SIZE);

pub fn ram_bytes() -> u64 {
    RAM_BYTES.load(core::sync::atomic::Ordering::Acquire)
}

#[cfg(all(target_os = "none", not(test)))]
pub mod gic;
pub mod uart;
#[cfg(all(target_os = "none", not(test)))]
pub mod usb;

#[cfg(all(target_os = "none", not(test)))]
#[path = "../qemu_virt/aspace.rs"]
pub mod aspace;
#[cfg(all(target_os = "none", not(test)))]
#[path = "../qemu_virt/mmu.rs"]
pub mod mmu;
