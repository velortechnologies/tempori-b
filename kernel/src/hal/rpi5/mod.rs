//! Raspberry Pi 5 / BCM2712 — bring-up constants.
//!
//! GIC-400 (`arm,gic-400`) MMIO: distributor at [`GICD_BASE`], CPU interface at [`GICC_BASE`].
//! See `docs/pi5.md`.

/// Board-wire console observed on the lab setup: RP1 `serial@30000`.
/// Firmware logs identify it as `RP1_UART 0000001c00030000`, and DT aliases map `serial0` / `uart0`
/// to RP1 while `/chosen/stdout-path` still points at `serial10`.
pub const PL011_BASE: u64 = 0x1c00030000;
/// RP1 `io_bank0` (RP2040-style GPIO): bus `0x400d0000` → CPU phys in the same `0x1c…` RP1 window as [`PL011_BASE`].
/// (Literals live in `boot.s`; keep these for docs / future Rust pinctrl.)
#[allow(dead_code)]
pub const RP1_IO_BANK0_BASE: u64 = 0x1c000d0000;
/// `GPIO_CTRL.FUNCSEL` for UART on header GPIO14 (TX) / 15 (RX); see RP1 / `bcm2712-rpi-5-b` pinctrl.
#[allow(dead_code)]
pub const RP1_GPIO_FUNCSEL_UART: u32 = 4;
/// GIC-400 distributor — `bcm2712.dtsi` `interrupt-controller@7fff9000` first `reg` bank.
pub const GICD_BASE: u64 = 0x107fff9000;
/// Legacy CPU interface — second `reg` bank (`GICD_BASE + 0x1000`), not `0x107fff7000` (below distributor).
pub const GICC_BASE: u64 = 0x107fffa000;
/// GIC virtual CPU interface region (`0x107fffc000` per `bcm2712` GIC `reg`); unused by stage-0, kept for lib export parity.
pub const GICR_BASE: u64 = 0x107fffc000;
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

#[cfg(all(target_os = "none", not(test)))]
#[path = "../gic400.rs"]
pub mod gic;
pub mod uart;
