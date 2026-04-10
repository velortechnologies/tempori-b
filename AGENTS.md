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
- No MMU, SMP, user mode, or allocator. **Kernel-only** round-robin scheduler + `svc` sleep/yield (see `docs/stage-0.md`).

## Build / test

- Kernel ELF: `cargo build -p kernel --target aarch64-unknown-none-softfloat`
- Boot banner includes **Board** (`RTOS_BOARD`, default `qemu-virt`) and **CPU** (from `-C target-cpu=` in `.cargo/config.toml`, else `generic`) plus the rustc triple.
- Host-only unit tests: `cargo test -p kernel` (constants / pure checks in `kernel` lib).
- QEMU smoke (boot banner + `CurrentEL=1` + multiple `A`/`B` thread lines): `just test` or
  `python3 scripts/qemu-smoke.py`
- Interactive boot (serial on stdio): `just boot-debug` / `just boot` (release), optional args → QEMU `-append` (e.g. `just boot-debug mode=test-timer`), or `python3 scripts/qemu-boot.py …`
- Release boot: `just boot-release` (sets `RTOS_KERNEL_RELEASE=1` for `qemu-boot.py`)
- Optional env: `QEMU_AARCH64` (path to QEMU), `QEMU_SMOKE_TIMEOUT` (seconds, default `12`),
  `STRICT_QEMU=1` (fail if QEMU is missing instead of skipping smoke).

## QEMU exit strategy (smoke / CI)

Smoke uses a **wall-clock timeout** around QEMU plus **serial capture** — the guest does **not**
rely on semihosting `SYS_EXIT` in stage 0. Documented here per forge consensus.

## Formatting

Run `cargo fmt --all` after Rust edits (`just fmt`).
