# Stage 0 — memory map, boot, IRQ

## QEMU

- Use **`-M virt,gic-version=3`**: this kernel programs **GICv3** redistributors @ `0x080A_0000`. The default `virt` machine may select **GICv2**, where that range is not the redistributor — MMIO then **faults** at EL1.
- **TCG quirk:** `-trace gicv3_cpuif_*` can show the CPU IRQ/FIQ lines staying low while `CNTP_CTL_EL0.ISTATUS` still sets; the idle loop therefore **also** polls `ISTATUS` and calls the same `timer_tick()` as the IRQ path so smoke tests and UART proof stay reliable.

## Load / link

- QEMU `-kernel` loads the ELF; link address **`0x4008_0000`** (`kernel/linker.ld`).
- Stack: **64 KiB** upward from BSS (`__stack_top`).

## Boot (EL2 → EL1)

QEMU `virt` commonly starts AArch64 guests at **EL2**. `boot.s`:

- Unmasks EL1 access to the **physical counter/timer** (`CNTHCTL_EL2`).
- Clears `CPTR_EL2` traps (FP/SIMD still **not** saved on IRQ — see below).
- Sets `ICC_SRE_EL2` so **GIC CPU interface system registers** are usable after drop.
- `eret` to **`kernel_rust_entry`** at **EL1h** with **DAIF** masked; Rust later **unmasks IRQs**.

## Vectors

- `VBAR_EL1` → `vectors` (2 KiB aligned).
- Timer IRQ is expected on **IRQ + SP_ELx** (offset **`0x280`**): `el1_irq_vector`.
- Frame (**272 bytes** on stack): **`x0–x30`**, **`ELR_EL1`**, **`SPSR_EL1`**, **8-byte pad** (matches `El1IrqFrame` in `kernel/src/main.rs` and the `x0` argument to `handle_irq_el1`).
- **FP/SIMD**: explicitly **out of scope** for stage 0 — widening the frame is a **stage ≥1** change.

## Devices

| Region        | Physical base   | Role                          |
|---------------|-----------------|-------------------------------|
| GIC D         | `0x0800_0000`   | Distributor (`GICD_*`)        |
| GIC RD/SGI    | `0x080A_0000` + stride | Redistributor + SGI/PPI bank |
| PL011 UART    | `0x0900_0000`   | Serial output                 |

PPI **30** is the **non-secure physical timer**. The vector table also hooks **FIQ + SP_ELx** (`0x300`) to the same handler, and boot uses **`daifclr #3`** (IRQ+FIQ), after observing TCG/`virt` timer delivery quirks.

## GIC + timer handler

- Distributor: **ARE_NS** + **Group1 enable** (see `gic::init`).
- Redistributor (CPU0 SGI frame): priority + **ISENABLER0** for PPI 30.
- CPU interface: `ICC_SRE_EL1`, **PMR**, **BPR1**, **IGRPEN1**, **EOImode split** (`ICC_CTLR_EL1`).
- Handler: `ICC_IAR1_EL1` → work (`'.'` + `CNTP_TVAL_EL0` reload) → **`ICC_EOIR1_EL1`** →
  **`ICC_DIR_EL1`**.

## Proof of work

One **`.`** per timer interrupt on PL011; UART is polled (FIFO not full) — acceptable for stage 0.
