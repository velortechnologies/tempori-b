//! Raspberry Pi 5 / BCM2712 — bring-up constants.
//!
//! `gicv2` / GIC-400 MMIO is **not** driven by the current kernel IRQ path (GICv3 + `ICC_*` on QEMU only).
//! See `docs/pi5.md`.

/// Board-wire console observed on the lab setup: RP1 `serial@30000`.
/// Firmware logs identify it as `RP1_UART 0000001c00030000`, and DT aliases map `serial0` / `uart0`
/// to RP1 while `/chosen/stdout-path` still points at `serial10`.
pub const PL011_BASE: u64 = 0x1c00030000;
/// GIC distributor (`gicv2` first `reg` bank in `bcm2712.dtsi`). Present for documentation / future GIC-400 work.
pub const GICD_BASE: u64 = 0x107fff9000;
/// Not a GICv3 redistributor base; placeholder so shared symbols exist. **Do not** use with current `gic` code.
pub const GICR_BASE: u64 = 0x107fffa000;
pub const GICR_SGI_OFFSET: u64 = 0x1_0000;
pub const PPI_ARCH_TIMER: u32 = 30;
pub const KERNEL_LINK_ADDR: u64 = 0x80000;
/// `clk_uart` = 9_216_000 Hz in DT; 115200 baud → divisor 5 (`9216000 / (16 * 115200)`).
pub const UART_IBRD: u32 = 5;
pub const UART_FBRD: u32 = 0;
/// 115200 baud if firmware drives this PL011 at **48 MHz** (Ferrum / `pi-2`: DTS ≠ firmware truth).
/// `48000000 / (16 * 115200) ≈ 26.0417` → `IBRD=26`, `FBRD=round(0.0417×64)=3`.
pub const UART_IBRD_CLOCK48: u32 = 26;
pub const UART_FBRD_CLOCK48: u32 = 3;
/// RP1 `serial@30000` — Linux clock driver uses **50 MHz** for `uartclk` (`pi-2` scroll / DTS gap).
/// `50000000 / (16 * 115200) ≈ 27.1267` → `IBRD=27`, `FBRD=round(0.1267×64)=8`.
pub const UART_IBRD_CLOCK50: u32 = 27;
pub const UART_FBRD_CLOCK50: u32 = 8;
