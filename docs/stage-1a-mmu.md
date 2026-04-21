# Temporis — stage 1A (`mmu-a`) — EL1 MMU on QEMU `virt`

The Emperor’s tithe here is **one translation regime, explicit regions, no allocator** — not a user-space VM.

## What 1A guarantees (QEMU `virt` only)

- **Identity map:** `VA == PA` for all kernel-visible addresses used at boot (see region table below).
- **4 KiB granule**, EL1 stage 1 only; **`TTBR0_EL1`** holds the **L1** table (39-bit `T0SZ=25` starts lookup at level 1 per ARM DDI0487 Table D4-12).
- **`TCR_EL1.EPD1=1`:** `TTBR1_EL1` is explicitly disabled so upper VAs fault instead of walking an empty TTBR1 (named constant in `kernel/src/bsp/qemu_virt/mmu.rs`).
- **Caches + MMU:** `SCTLR_EL1.M|C|I` enabled after table programming, `dsb sy` / `isb` bracketing the `SCTLR_EL1` write (Ferrum / `rtos/meetings/mmu-a`).
- **Permissions:** `.text.boot` + `.text` **RX** (PXN=0), `.rodata` **RO+PXN**, `.data`/`.bss`/stacks/pool **RW+PXN**; DTB low RAM **RO+PXN**; PL011 + GIC **Device-nGnRnE**.
- **Static page-table pool** in `.bss.mmu_early` (see arithmetic in `kernel/src/bsp/qemu_virt/mmu.rs`); **no runtime allocation**.
- **Local TLB maintenance** (`tlbi vmalle1` + barriers) before first fetch under `M=1`.
- **Pi 5 / other boards:** MMU path is **not** enabled in this stage (stub `init_identity_el1`).

## What is explicitly *not* 1A

Deferred to later work (e.g. `mmu-b`): per-task address spaces, ASIDs, user copy helpers, demand paging, SMP TLB shootdown, non-identity kernels.

## Authoritative region list (`qemu-virt`)

| Region | Base | Size | Type | PTE intent |
|--------|------|------|------|--------------|
| DTB + low RAM (incl. image below link) | `0x4000_0000` | first 2 MiB via L3 | Normal WB | 4 KiB mix: DTB RO+PXN, text RX, rodata RO+PXN, RW+PXN for data/BSS/stacks/pool; remainder RW+PXN |
| RAM continuation | `0x4020_0000` | `62 MiB` (31×2 MiB) | Normal WB | 2 MiB blocks RW+PXN (covers `64 MiB` total from RAM base) |
| GIC D + GIC RD (same 2 MiB line) | `0x0800_0000` | `2 MiB` | Device nGnRnE | L2 block (`AP` must allow PL011-style stores — **RW** at EL1 for these slots; `RO` faulted under QEMU bring-up) |
| PL011 UART | `0x0900_0000` | `2 MiB` | Device nGnRnE | L2 block (2 MiB-aligned slot; same `AP_RW` note as GIC) |
| Arch timer | — | — | (system regs) | No MMIO mapping |

## Verification

- Default QEMU smoke unchanged for existing modes (MMU on for `virt`).
- **`mode=test-mmu-fault`:** deliberate unmapped read at `0x5000_0000` → EL1 data abort; serial shows `Data Abort`, `iss=`, `dfsc=`, and a **translation fault** class string from `report_el1_sync_abort` (`scripts/qemu-smoke.py`).

## Linker alignment

`kernel/linker.ld` pins **4 KiB** ends for `.text`, `.rodata`, and `.data` so permission boundaries are not lying about mixed pages.
