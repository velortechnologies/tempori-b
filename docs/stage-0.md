# Temporis — stage 0 — memory map, boot, IRQ, threading (kernel-only)

## QEMU

- Use **`-M virt,gic-version=3`**: this kernel programs **GICv3** redistributors @ `0x080A_0000`. The default `virt` machine may select **GICv2**, where that range is not the redistributor — MMIO then **faults** at EL1.
- **TCG quirk:** the arch timer may set `CNTP_CTL_EL0.ISTATUS` without raising CPU IRQ/FIQ. The **idle** thread therefore issues **`svc #26, x8=2`** on a throttled spin (and when `ISTATUS` is set) so timer-driven scheduling still runs with a valid EL1 sync frame.

## Load / link

- QEMU `-kernel` loads the ELF; link address **`0x4010_0000`** (`kernel/linker.ld`). The image is placed **+1 MiB** above RAM base so QEMU can fit the guest DTB below the ELF (QEMU writes `/chosen/bootargs` into that DTB in the gap `[RAM base, image_low)`; a **512 KiB** gap was too small for current `virt` DTBs).
- **Boot stack:** **64 KiB** after BSS (`__stack_top`).
- **IRQ dispatch stack:** **8 KiB** below the boot stack (`__irq_stack_top`) so Rust can run `irq_dispatch_rust` / `sync_dispatch_rust` without clobbering the per-thread exception frame.

## Boot parameters (DTB `bootargs`)

- **Bare-metal ELF** on `virt`: QEMU places the generated DTB at **RAM start `0x4000_0000`** (see [QEMU virt — bare-metal](https://www.qemu.org/docs/master/system/arm/virt.html#hardware-configuration-information-for-bare-metal-programming)); `x0` is **not** relied on. `boot.s` still saves `x0` into `x19` for Linux-style boot if a future loader passes a pointer.
- Rust reads `/chosen/bootargs` via a **small big-endian FDT walker** (`kernel/src/fdt.rs`), then parses **`mode=`** in `kernel/src/boot_params.rs` (host unit tests cover the parser).
- **Modes:** `mode=regular` (default if missing/invalid) — static **ASCII figlet** banner (`figlet -f speed Nucleus paratus`, source `kernel/res/nucleus_banner.txt`); `mode=test-timer` — **``.`** per logical timer tick from **idle** (not IRQ); `mode=test-scheduler` — A/B/`T=<ms>ms` demo threads; `mode=test-mmu-fault` — MMU abort diagnostic path (QEMU `virt`, stage 1A).
- QEMU: pass e.g. **`-append 'mode=test-scheduler'`** (merged into DTB `bootargs`; other tokens such as `console=…` are ignored except for optional diagnostics).

## Boot (EL2 → EL1)

QEMU `virt` commonly starts AArch64 guests at **EL2**. `boot.s`:

- Unmasks EL1 access to the **physical counter/timer** (`CNTHCTL_EL2`).
- Clears `CPTR_EL2` traps (FP/SIMD still **not** saved on IRQ — see below).
- Sets `ICC_SRE_EL2` so **GIC CPU interface system registers** are usable after drop.
- `eret` to **`el1_boot`**, then **`mov x0, x19`** and **`bl kernel_rust_entry`** (DTB pointer or zero) at **EL1h** with **DAIF** masked; Rust later **unmasks IRQs**.

## Vectors

- `VBAR_EL1` → `vectors` (2 KiB aligned).
- **Synchronous exception** from EL1 with **SP_ELx** (offset **`0x200`**): `el1_sync_vector` — used for **`svc`** (yield, sleep-until, idle timer poll).
- **IRQ + SP_ELx** (offset **`0x280`**): `el1_irq_vector`.
- Frame (**272 bytes** on stack): **`x0–x30`**, **`ELR_EL1`**, **`SPSR_EL1`**, **8-byte pad** (`El1IrqFrame` in `kernel/src/main.rs`).
- **FP/SIMD**: explicitly **out of scope** — widening the frame is a **stage ≥1** change.

## Devices

| Region        | Physical base   | Role                          |
|---------------|-----------------|-------------------------------|
| GIC D         | `0x0800_0000`   | Distributor (`GICD_*`)        |
| GIC RD/SGI    | `0x080A_0000` + stride | Redistributor + SGI/PPI bank |
| PL011 UART    | `0x0900_0000`   | Serial output                 |

PPI **30** is the **non-secure physical timer**. **FIQ + SP_ELx** (`0x300`) uses the same IRQ path; boot uses **`daifclr #3`** (IRQ+FIQ).

## GIC + timer

- Same bring-up as before (`gic::init`): ARE_NS, PPI 30 enable, **EOImode split**.
- **IRQ path:** `irq_dispatch_rust` ACKs the interrupt, **`timer::rearm_periodic()`**, then `sched::on_timer_tick()` — **no UART** in the IRQ handler.
- **Context switch:** `switch_context` + `irq_dispatch_asm_tail` in `kernel/src/switch.s` (LR is preserved across `bl switch_context` with **`x17`**).

## Time + scheduler (stage-0 contract)

- **Monotonic clock:** `time::counter()` / `freq()` / `monotonic_ns()` from **`CNTPCT_EL0`** / **`CNTFRQ_EL0`**. The formula is **architecturally** correct (counter × 1e9 / frequency).
- **QEMU TCG vs wall clock:** under **TCG**, `CNTPCT_EL0` advances with **emulated instruction progress**, not host wall time. Guest “seconds” can be **much shorter or longer** than real seconds. The clock is **self-consistent** (monotone, consistent with `CNTFRQ_EL0`), but **do not expect** guest monotonic ms to track a stopwatch on the host. CI therefore checks **`T=<ms>ms` lines are strictly increasing**, not equality with wall time.
- **Threads:** single CPU, **kernel-only**, **plain round-robin**; `Thread::weight` is **reserved** (future weighted RR). In **`mode=test-scheduler`**, demo threads **A**, **B**, and **time** print **`T=<ms>ms`** (~1 s guest sleep between lines). **`regular`** / **`test-timer`** keep those threads **asleep** so only idle runs (plus timer dots in `test-timer`).
- **Syscalls:** `svc #26, x8=0` yield, `svc #26, x8=1` sleep-until (`x0` = deadline ns), `svc #26, x8=2` idle timer poll (rearm + tick). `sched::on_timer_tick` bumps a **logical tick counter** used for `test-timer` dots from idle.

## Proof of work

Serial boot lines use the **`temporis stage0:`** prefix (see `kernel/src/main.rs`). On **QEMU `virt`**, the kernel also prints **`mmu-a: EL1 stage-1 MMU on (identity PA==VA)`** after the PL011 is live (stage 1A — see `docs/stage-1a-mmu.md`).

`scripts/qemu-smoke.py` runs **five** QEMU captures:

1. **No `-append`:** ASCII **Nucleus paratus** banner (first figlet line `_____   __            ______`), **no** `A\n`/`B\n`.
2. **`-append 'mode=test-scheduler'`:** boot banner, **no** regular ASCII banner, **multiple `A\n`/`B\n`**, **≥2** `T=<ms>ms` with **strictly increasing** `ms`.
3. **`-append 'mode=test-timer'`:** **no** regular ASCII banner, **several `.`** on serial, **no** A/B scheduler lines.
4. **`-append 'mode=test-ipc'`:** IPC demo lines (unchanged contract).
5. **`-append 'mode=test-mmu-fault'`:** boot banner + `CurrentEL=1` + deliberate unmapped read; serial must show **Data Abort** diagnostics (`dfsc=` / translation fault text) — **no** `] 0: ready` (scheduler not started).
