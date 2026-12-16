# Temporis — stage 1B (`mmu-b`) — address spaces on QEMU `virt`

Stage 1B adds a **minimal** per–address space layer on top of **stage 1A** (`mmu-a`) identity EL1 mapping. Scope matches `rtos/meetings/mmu-b` (Logis / Ferrum / Cogis): **explicit** objects, **safe** `TTBR0` switching, **validated** user-window copy, and **asymmetric** faults (user-window sync path can be handled without panicking the kernel in the smoke harness).

## What stayed from `mmu-a`

- **4 KiB** granule, **EL1** stage 1, **L1** is the root in **`TTBR0_EL1`**, `T0SZ=25` (translation starts at level 1 per DDI0487).
- **`TCR_EL1.EPD1=1`**: `TTBR1` not used; the **logical** “kernel in TTBR1 / user in TTBR0” split is approximated in this tree by a **template-cloned** `TTBR0` (kernel GiB slots shared with the audited identity map) plus a **reserved user VA window** — a documented stepping stone before a KVA relink and true `TTBR0`/`TTBR1` duality.
- **Single-core** TLB: **no ASIDs**; on address-space change: **`TTBR0` write → `isb` → `dsb ish` → `tlbi vmalle1` → `dsb ish` → `isb`** (see `kernel/src/switch.s`, `rtos/meetings/mmu-b` / Ferrum).

## Ownership (Ferrum I)

- **`Aspace`** (opaque **physical** L1 root) is owned **1:1** with the test threads that use it; the scheduler only reads `Thread::ttbr0_root` to publish `sched_irq_switch.new_ttbr0`.
- Teardown for `mmu-b` in this tree is **not** exercised (no destroy path); the pool bump is only consumed at boot in test modes.

## Pool (Ferrum IV)

- First **`KERNEL_PTE_EARLY_PAGES` (6)** pages: unchanged **`mmu-a`** contract.
- Next **`STAGE1B_EXTRA_PT_PAGES` (64)** pages: stage-1B tables (`kernel/src/hal/qemu_virt/mmu.rs`).

## User VA window

- **Base** **`0x1_0000_0000`**, L1 index **4**; end **`USER_TEST_LIMIT` (`0x1_0000_4000`)** — hard limit for `copy_{from,to}_user` and FAR classification in the smoke.
- **Page granularity**; **one** mapped user page in the E2E demo (phys scratch **0x40a0_0000** / **0x40a0_1000** for threads, **0x40c0_0000** for the deliberate fault smoke).

## User copy (Ferrum III / Cogis)

- **No** exception fixup: **page walk** in software over the **current** `TTBR0` L1/L2/L3, then `read_volatile` / `write_volatile` to the mapped PA. Unmapped/permission-mismatched access returns **`None`** — no “probe load” on unknown PTEs in the `copy_*` helpers.
- A **deliberate** unmapped VA (**`0x1_0000_2000`**) triggers an **EL1** data abort; in **`mode=test-mmu-b`** the sync handler can **advance** `ELR+4` when **`FAR` ∈ [USER_TEST_BASE, USER_TEST_LIMIT)** so the **kernel** continues (Ferrum acceptance: bad user-range access does not blindly hang in `wfi`).

## Deferred (explicit non-goals of `mmu-b`)

- Pager, demand paging, CoW, SMP shootdown, **ASID** allocator, `TTBR1` kernel high relocation, full EL0/FP exception parity — as in the meeting’s exit criteria vs non-goals.

## Boot

- **`-append 'mode=test-mmu-b'`**: banner + `mmu-b:` smoke lines + `t1`/`t2` **distinct** uqword lines under timer preemption (distinct `TTBR0` + TLB policy).
