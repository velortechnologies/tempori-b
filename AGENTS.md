# Temporis stage 0 — agent / maintainer brief

Doctrine for this repo is **minimal bare-metal on QEMU `virt`**, not a full OS. The Throne’s
tithe is **small modules, explicit invariants, verified output** — not cargo-cult `async`.

## Target

- Machine: `qemu-system-aarch64 -M virt,gic-version=3` (single core for stage 0; **GICv3** required — default `virt` may pick GICv2 and our redistributor MMIO will fault).
- Kernel ELF is linked at **`0x4010_0000`** so the guest DTB (incl. `-append` → `/chosen/bootargs`) fits below the image on `virt`; see `docs/stage-0.md`.
- UART: **PL011** @ `0x0900_0000`.
- Interrupts: **ARM GICv3** (distributor @ `0x0800_0000`, redistributors from `0x080A_0000`).
- Timer: **ARM generic timer** physical (`CNTP_*_EL0`), PPI **30**, via GIC; **FIQ unmasked** as well as IRQ (`daifclr #3`) because some `virt`/CPU combos deliver the timer as **FIQ** (see `vectors.s` offset `0x300`).
- Exception level: **EL1 only at runtime**; boot may enter at **EL2** and the stub **drops to EL1**
  before `VBAR_EL1` is trusted.

## Context / scope (stage 0)

- IRQ path saves/restores **GPRs `x0–x30`**, **`ELR_EL1`**, **`SPSR_EL1`** (see `kernel/src/vectors.s`).
- **FP/SIMD are explicitly out of scope** — document before widening exception frames.
- GIC: **EOImode split** — handler does **`ICC_EOIR1_EL1`** then **`ICC_DIR_EL1`** for the ACKed INTID.
- **MMU (QEMU `virt` only, stage 1A):** identity EL1 stage-1 map before UART/DTB (`kernel/src/hal/qemu_virt/mmu.rs`, `bsp::init_mmu_el1_identity`); see `docs/stage-1a-mmu.md`. No per-task VM, SMP, user mode, or allocator. **Kernel-only** round-robin scheduler + `svc` sleep/yield (see `docs/stage-0.md`).

## Build / test

- Kernel ELF: `cargo build -p kernel --target aarch64-unknown-none-softfloat`
- Boot banner includes **Board** (`RTOS_BOARD`, default `qemu-virt`) and **CPU** (from `-C target-cpu=` in `.cargo/config.toml`, else `generic`) plus the rustc triple.
- Host-only unit tests: `cargo test -p kernel` (constants / pure checks in `kernel` lib).
- QEMU smoke (boot banner + `CurrentEL=1` + multiple `A`/`B` thread lines): `just test` or
  `python3 scripts/qemu-smoke.py`
- Interactive boot (serial on stdio): `just boot-debug` / `just boot` (release), optional args → QEMU `-append` (e.g. `just boot-debug mode=test-timer`), or `python3 scripts/qemu-boot.py …`
- USB host QEMU: `just test-usb` / `just test-usb-e2e`; guest `just test-usb-guest` (virt direct + hub, Zero DWC2 BOT, then `just test-usb-vfs`: `/bird/dev/sda` read by peer `blkread`, then `just test-usb-hotplug`: unplug and replug) on `virt`+`qemu-xhci`; Zero BOT alone `just test-zero2w-usb-bot` — see `docs/usb.md`.
- Allocate new SVC selectors via docs/syscalls.md and abi/syscalls.rs, never a new literal in the legacy range.
- Zero 2 W **BROKEN** (`RTOS_BOARD=rpi-zero2w`): `just test-zero2w` / `just test-zero2w-el0` / `just test-zero2w-usb-el0` — HAL + EL0 + Usb0 Dwc2; `just test-zero2w-smp` / `just test-zero2w-i2c` — userspace on four cores (`./run-bird --zero2w`) and I2C1; QEMU only, no board boot verified; boots with DTB + `-initrd` + `-append` (`docs/zero2w.md`, `docs/zero2w-el0.md`).
- Release boot: `just boot-release` (sets `RTOS_KERNEL_RELEASE=1` for `qemu-boot.py`)
- Optional env: `QEMU_AARCH64` (path to QEMU), `QEMU_SMOKE_TIMEOUT` (seconds, default `12`),
  `STRICT_QEMU=1` (fail if QEMU is missing instead of skipping smoke).

## QEMU exit strategy (smoke / CI)

Smoke uses a **wall-clock timeout** around QEMU plus **serial capture** — the guest does **not**
rely on semihosting `SYS_EXIT` in stage 0. Documented here per forge consensus.

## Raspberry Pi 5 (lab, optional)

Real-hardware flow is **off** the default QEMU gate. See **`docs/pi5.md`**.

- Serial-only smoke: **`just test-pi5`** with **`PI5_HOST=root@…`** (non-destructive over SSH).
- Full flash + boot + serial: **`just pi5-full-rite`** with **`PI5_HOST`** and **`PI5_I_WILL_FLASH_SDA=1`**
  (human) **or** **`PI5_AUTOMATED_RITE=1`** (machine spirit / CI in a **trusted** lab only — still
  flashes **`/dev/sda1`** on the management host).


## Formatting

Run `cargo fmt --all` after Rust edits (`just fmt`).

## Tempori Bird: Velor Atlas is part of the main push checklist

Before pushing commits to `main`, review the whole outgoing range, not just
the last commit. If architecture changes or a module is added, moved, removed
or renamed, update the public Velor Atlas section in the same delivery
(`atlas` repository, `docs/tempori-bird/`, https://atlas.velor.is/tempori-bird/).
Update affected source maps, interfaces, diagrams and their sources, profiles,
limitations and verification notes. Check the rendered pages and links.
Keep the R&D / no release notice until release status explicitly changes.
Never publish private infrastructure, credentials or board-specific secrets.
Report the matching Atlas revision and publication status; if Atlas access or
publishing is blocked, flag it before the main push rather than silently skipping it.
