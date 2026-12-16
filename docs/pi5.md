# Raspberry Pi 5 — lab access and bring-up notes (Temporis stage 0)

This document records **how to reach the board** and how the **in-tree `RTOS_BOARD=rpi5`** build differs from the default QEMU `virt` target. It does **not** claim full Pi 5 parity with the GICv3 + redistributor path used on `virt`.

## Lab access (forge)

- **Management host:** `ssh root@10.90.1.120`
- **Board serial:** `/dev/ttyUSB0`, **115200** 8N1 (default)
- **SD card block device on the management host (when the card is attached to the host):** **`/dev/sda`** — **`/dev/sda1`** is the **FAT boot** partition (replace `kernel_2712.img` / `kernel8.img` per firmware); **`/dev/sda2`** is legacy Linux and may be wiped. (`/dev/sg0` may also exist for the same card; **mount and flash use `sda1`**, not `sg`.)

## Power / SD routing

- **`devboard on`** — connect the SD card to the Pi 5 and power the board on. **Unmount** the card from the host first if it was mounted.
- **`devboard off`** — power the board off and attach the SD to the host (e.g. for imaging).

## Data safety

Everything on the card (e.g. under **`/dev/sda`**) may be wiped during bring-up experiments. Treat it as **expendable** test media.

## Build (`RTOS_BOARD=rpi5`)

The kernel `build.rs` selects `kernel/linker-rpi5.ld` (image linked at **`0x0008_0000`**, typical AArch64 `kernel8.img` entry used by Pi firmware flows) and enables `cfg(board = "rpi5")`.

BSP constants for MMIO and UART divisors are aligned with Linux **`bcm2712.dtsi`** (e.g. PL011 **`uart0`** @ **`0x107d001000`**, **`clk_uart` = 9.216 MHz** → **IBRD=5**, **FBRD=0** for **115200** baud).

```bash
RTOS_BOARD=rpi5 cargo build -p kernel --target aarch64-unknown-none-softfloat
```

Default remains **`RTOS_BOARD=qemu-virt`** (normalized to `board="qemu_virt"`); CI and `just test` use that path.

## FDT / `bootargs`

On Pi 5, the boot loader normally passes a valid DTB pointer in **x0**. The FDT helper uses that pointer and **does not** fall back to QEMU’s fixed RAM-base DTB (`0x4000_0000`).

## GIC / IRQs

The **runnable** QEMU path programs **GICv3** and uses **ICC_*\*** system registers plus the `virt` distributor / redistributor map.

The Pi 5 device tree describes **`arm,gic-400`**: distributor **`0x107fff9000`**, legacy CPU interface **`0x107fffa000`** (`bcm2712.dtsi` `reg` banks), **not** the GICv3 `ICC_*` programming model used on `virt`.

For **`RTOS_BOARD=rpi5`** today:

- **`gic::init`** programs **GIC-400** minimally for **PPI 30** (ARM arch timer): distributor + `GICC_*` PMR/BPR/CTLR, PPI unmasked, then EL1 **IRQ+FIQ** unmasked after init (`DAIFClr` path in `main.rs`). Immediately after init, **`gic::report_bringup_snapshot`** prints one line of **`GICD_*` / `GICC_*` / `CNTP_CTL_EL0`** readbacks on serial (`temporis stage0: gic:`) for lab diagnosis if timer IRQs stay at zero.
- After **`arch_timer::rearm()`** in `main.rs`, **`arch_timer::uart_report_cntp_line`** prints **`temporis stage0: arch-timer-post-rearm`** with **`CNTP_CTL_EL0` / `CNTP_CVAL_EL0` / `CNTPCT_EL0`** (post-programming — complements the pre-rearm `CNTP_CTL` inside the GIC snapshot). Hard-realtime harnesses on Pi5 also emit **`temporis: rt-cntp phase=…`** at each measured phase start (idle, yield-storm, ipc-handoff).
- **`irq_dispatch_rust`** ACK/EOIs via the `GICC_IAR` / `GICC_EOIR` path (Pi) or GICv3 split-EOI path (QEMU), then rearms the one-shot physical timer.
- **Hard-realtime (`mode=test-hard-realtime*`)** tallies **real** arch-timer IRQ/FIQ handler entries (`real_timer_irq_fiq_count=` in each phase summary). On Pi 5, **zero** deliveries ⇒ **`VERDICT: NOT_AUTHORITATIVE_INTERRUPTS_DISABLED`** (no RT-1 PASS/FAIL against thresholds until interrupts are proven on serial — see `rtos/meetings/rt-1-a-gic-etc`).

Some bring-up paths may still use **`svc #26, x8=2`** / **`CNTP_*_EL0`** polling where IRQs are intentionally not part of the story; do not confuse that with interrupt-driven hard-realtime evidence.

## Serial smoke (first proof on wire)

The USB UART is on the **management host** (see [Lab access](#lab-access-forge)), not on every developer laptop. From your checkout, point the script at that host:

**`just test-pi5`** is **non-destructive** (serial only). **`just pi5-full-rite`** performs the **SD flash** rite.

```bash
PI5_HOST=root@10.90.1.120 just test-pi5
```

Or:

```bash
PI5_HOST=root@10.90.1.120 python3 scripts/pi5-smoke.py
```

The script runs **`stty`** + **`timeout`** + **`cat`** on the remote over **`ssh`** (BatchMode, 115200 8N1). **`PI5_SERIAL`** is the device path **on the remote** (default `/dev/ttyUSB0`).

**Local mode** (no **`PI5_HOST`**): opens **`PI5_SERIAL`** on *this* machine with `termios` — use after **`ssh root@10.90.1.120`** if you prefer to run the script from a shell on the management host.

**Pass:** capture contains `temporis stage0: boot OK`, `CurrentEL=1`, and **`Board: rpi5`**.

Env: **`PI5_HOST`**, **`PI5_SERIAL`**, **`PI5_SMOKE_TIMEOUT`**, **`PI5_SSH_OPTS`** (extra `ssh` args), **`PI5_NO_BUILD=1`**, **`STRICT_PI5=1`** (local-only: fail if local device missing; with **`PI5_HOST`**, SSH/banner failures always exit non-zero).

## Full lab rite (build → `objcopy` → flash → power → serial)

**Destructive** on the **management host**: mounts **`PI5_BOOT_PART`** (default **`/dev/sda1`**), overwrites the active **`kernel*.img`**, runs **`devboard off` / `devboard on`**. The script **logs** `BOOT_DEV`, lists existing `kernel*.img`, and picks the flash target in firmware order: **`config.txt` `kernel=`** basename first (what the bootloader loads when set), else **`kernel_2712.img`** if present, else **`kernel8.img`**, else default **`kernel8.img`**. Optional **`PI5_MIRROR_STANDARD_KERNELS=1`** also writes the same image to **`kernel_2712.img`** and **`kernel8.img`** with per-file SHA-256 checks (filename-arbitration bring-up).

From your dev machine (local **`llvm-objcopy`** / `OBJCOPY`, then **`scp`** to the host):

```bash
export PI5_HOST=root@10.90.1.120
export PI5_I_WILL_FLASH_SDA=1
just pi5-full-rite
```

**Machine spirits / CI** (trusted lab only): same rite with explicit automation ack — **`PI5_AUTOMATED_RITE=1`** instead of **`PI5_I_WILL_FLASH_SDA=1`** (equivalent destructive scope; use in guarded runners, never on random hosts).

Or `python3 scripts/pi5-full-rite.py`. **`PI5_SKIP_FLASH=1`** skips mount/write/`devboard` and only runs the **SSH serial** check (no flash acknowledgment required then).

### Hash chain (Logis / Ferrum)

The full rite logs **SHA-256** of the raw kernel image **before** mount, verifies the staging file on the management host, and verifies again **after** `cp`+`sync` to the FAT target. A mismatch aborts the rite (truncated `scp`, wrong disk, etc.).

### `config.txt` / UART mux (Ferrum)

Bare metal only pokes PL011 MMIO; it does **not** set GPIO pinmux. If **`enable_uart=1`** is missing, firmware may leave UART TX disconnected and serial shows **zero bytes**. The flash rite logs relevant `config.txt` lines and **appends `enable_uart=1`** when no `enable_uart=` key exists (or creates `config.txt` if absent). Warnings are printed for `enable_uart=0` or `arm_64bit=0`.

### `cmdline.txt` / `mode=` (meeting `ipc-pi5`)

On Pi 5, firmware builds FDT `/chosen/bootargs` from the FAT **`cmdline.txt`** (unlike QEMU, where `-append` injects `bootargs`). The full rite can merge a kernel **`mode=`** token while the boot partition is mounted:

- **`PI5_CMDLINE_MODE=test-ipc`** — strip any existing `mode=*` words from `cmdline.txt`, append `mode=test-ipc`, then flash the kernel as usual. Value must match `[a-z0-9-]{1,48}` (same shape as `kernel/src/boot_params.rs` modes).

Serial gate for the IPC demo on real iron:

- **`PI5_EXPECT_TEST_IPC=1`** — require `ipc: A start` / `ipc: B start`, no figlet regular banner, and at least **`PI5_TEST_IPC_MIN_LINES`** timestamped `sender -> receiver: n` lines (default **20**, ~20 s of B’s 1 s sleep). Use with **`PI5_SMOKE_TIMEOUT`** ≥ **35** if you rely on the script’s auto bump, or set it explicitly. **`PI5_DUAL_BAUD`** defaults **off** for this pass so the full capture window stays at 115200.

Example (destructive flash ack required — see above):

```bash
export PI5_HOST=root@10.90.1.120
export PI5_I_WILL_FLASH_SDA=1
export PI5_CMDLINE_MODE=test-ipc
export PI5_EXPECT_TEST_IPC=1
# optional: export PI5_TEST_IPC_MIN_LINES=20
just pi5-full-rite
```

Paste **`pi5-full-rite[scroll-evidence]`** plus **raw serial** into Tabularium **`rtos/meetings/ipc-pi5`** for the Inquisition record.

### `mode=test-irq-latency` (RT-3a)

Use **`just flash test-irq-latency`** (sets **`PI5_CMDLINE_MODE`** + **`PI5_EXPECT_TEST_IRQ_LATENCY=1`**, long capture) or **`just pi5-irq-latency-evidence`** for three release runs that append serial to **`docs/pi5-irq-latency.md`** and emit **`artifacts/rt3a-tabularium-mirror.md`** (gitignored) for pasting into Tabularium. Meeting scroll: **`rtos/meetings/rt-3a-latency`**. See **`docs/pi5-irq-latency.md`**. For **QEMU-only** triple reference artifacts (not Pi), **`just collect-rt3a-qemu-reference`** → **`docs/rt3a-irq-latency-qemu-reference-runs.md`**. Pi 5 triple evidence (when the lab rite succeeds): **`docs/rt3a-pi5-irq-latency-evidence-runs.md`**.

### UART-only probe (`pi5-probe`)

For “first byte on wire” without FDT/scheduler noise:

```bash
RTOS_BOARD=rpi5 cargo build -p kernel --target aarch64-unknown-none-softfloat --features pi5-probe
```

Flash that image with the usual rite; set **`PI5_PROBE_BUILD=1`** so the rite builds with the feature and accepts serial line **`temporis pi5 probe: alive`** instead of the full stage0 banner. For serial-only checks on an already-flashed probe image, use **`PI5_EXPECT_PROBE=1`** (and optionally **`PI5_PROBE_BUILD=1`** if you want a local rebuild).

## Lab baseline vs Temporis (meeting `pi-2`)

Serial output from **Linux** (e.g. Raspberry Pi OS using `kernel8.img`) shows the **USB-UART path and power rite** can work. It does **not** prove our **bare-metal** image was flashed to the slot firmware loads, nor that our **hardcoded PL011 divisors** match firmware’s UART clock — Linux typically queries the firmware mailbox. Use **`pi5-full-rite[scroll-evidence]`** (`KERNEL_ON_FAT`, per-file sha256, sibling **WARNING** when the other standard slot still holds a different image) plus raw probe capture for Temporis proof.

## Acceptance (meeting gate)

- **QEMU:** `just test` / `cargo test -p kernel` stay green with default board.
- **Pi 5:** **`just test-pi5`** / `pi5-smoke.py` for serial-only; **`just pi5-full-rite`** for the **full flash rite** (**`PI5_I_WILL_FLASH_SDA=1`** or **`PI5_AUTOMATED_RITE=1`**). Forge meeting notes: **`rtos/meetings/pi-2`** (Tabularium).
