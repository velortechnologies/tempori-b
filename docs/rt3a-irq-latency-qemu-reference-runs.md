# RT-3a — QEMU reference captures (`mode=test-irq-latency`)

**Not Pi 5 evidence.** Per `rtos/meetings/rt-3a-latency`, authoritative IRQ latency numbers come from **Raspberry Pi 5** serial (`Board: rpi5`, `SAMPLE_CAP=512`). This file is three successive **QEMU `virt`** boots for harness / CI comparison only (`SAMPLE_CAP=64` on `qemu_virt`).

- collected_at: `2026-04-23T00:27:35Z`
- kernel git: `8203b9307f6271f815f87809c5e272c6d8779bc8`
- ELF profile: `release`
- QEMU: `/opt/homebrew/bin/qemu-system-aarch64`
- machine: `virt,gic-version=3`

---

### QEMU run 1/3 — 2026-04-23T00:27:35Z (UTC)

```text
temporis stage0: mmu-a: EL1 stage-1 MMU on (identity PA==VA)
temporis stage0: boot OK
temporis stage0: Board: qemu-virt
temporis stage0: CPU: cortex-a72 (rustc target aarch64-unknown-none-softfloat)
temporis stage0: CurrentEL=1 (expect 1 == EL1)
[0.002348] 0: ready
irq-latency: RT-3 summary (Omnissiah measures; incense forbidden)
irq-latency: samples=64
irq-latency: board=qemu-virt (QEMU/TCG comparison artifact; Pi 5 is authority)
irq-latency: qemu_caveat=RT-3 stamps also run on idle svc#2 path when PPI IRQ is sparse (TCG)
irq-latency: timer=arch CNTP_CVAL_EL0 one-shot vs min(earliest_sleeper,periodic) rearm
irq-latency: delivery = CNTPCT_EL0@irq_dispatch_pre_on_timer_tick - CNTP_CVAL_EL0@same
irq-latency: wake_to_thread = CNTPCT_EL0@thread_resume - CNTPCT_EL0@irq_entry
irq-latency: timer_PPI_path=GICv3_Group1NS_ICC_IAR1_EL1 (see bsp/qemu_virt/gic.rs)
irq-latency: delivery_ticks min=0 mean=432 p99=1500 max=2624
irq-latency: delivery (representative mean) ticks=432 ns~=6912
irq-latency: wake_to_thread_ticks min=125 mean=298 p99=812 max=4250
irq-latency: wake_to_thread (representative mean) ticks=298 ns~=4768
irq-latency: logger=async_uart_queue (idle drains); no per-sample UART in IRQ path
irq-latency: VERDICT=COMPLETE
```

### QEMU run 2/3 — 2026-04-23T00:27:35Z (UTC)

```text
temporis stage0: mmu-a: EL1 stage-1 MMU on (identity PA==VA)
temporis stage0: boot OK
temporis stage0: Board: qemu-virt
temporis stage0: CPU: cortex-a72 (rustc target aarch64-unknown-none-softfloat)
temporis stage0: CurrentEL=1 (expect 1 == EL1)
[0.002752] 0: ready
irq-latency: RT-3 summary (Omnissiah measures; incense forbidden)
irq-latency: samples=64
irq-latency: board=qemu-virt (QEMU/TCG comparison artifact; Pi 5 is authority)
irq-latency: qemu_caveat=RT-3 stamps also run on idle svc#2 path when PPI IRQ is sparse (TCG)
irq-latency: timer=arch CNTP_CVAL_EL0 one-shot vs min(earliest_sleeper,periodic) rearm
irq-latency: delivery = CNTPCT_EL0@irq_dispatch_pre_on_timer_tick - CNTP_CVAL_EL0@same
irq-latency: wake_to_thread = CNTPCT_EL0@thread_resume - CNTPCT_EL0@irq_entry
irq-latency: timer_PPI_path=GICv3_Group1NS_ICC_IAR1_EL1 (see bsp/qemu_virt/gic.rs)
irq-latency: delivery_ticks min=0 mean=482 p99=1625 max=2124
irq-latency: delivery (representative mean) ticks=482 ns~=7712
irq-latency: wake_to_thread_ticks min=187 mean=395 p99=687 max=4937
irq-latency: wake_to_thread (representative mean) ticks=395 ns~=6320
irq-latency: logger=async_uart_queue (idle drains); no per-sample UART in IRQ path
irq-latency: VERDICT=COMPLETE
```

### QEMU run 3/3 — 2026-04-23T00:27:35Z (UTC)

```text
temporis stage0: mmu-a: EL1 stage-1 MMU on (identity PA==VA)
temporis stage0: boot OK
temporis stage0: Board: qemu-virt
temporis stage0: CPU: cortex-a72 (rustc target aarch64-unknown-none-softfloat)
temporis stage0: CurrentEL=1 (expect 1 == EL1)
[0.002540] 0: ready
irq-latency: RT-3 summary (Omnissiah measures; incense forbidden)
irq-latency: samples=64
irq-latency: board=qemu-virt (QEMU/TCG comparison artifact; Pi 5 is authority)
irq-latency: qemu_caveat=RT-3 stamps also run on idle svc#2 path when PPI IRQ is sparse (TCG)
irq-latency: timer=arch CNTP_CVAL_EL0 one-shot vs min(earliest_sleeper,periodic) rearm
irq-latency: delivery = CNTPCT_EL0@irq_dispatch_pre_on_timer_tick - CNTP_CVAL_EL0@same
irq-latency: wake_to_thread = CNTPCT_EL0@thread_resume - CNTPCT_EL0@irq_entry
irq-latency: timer_PPI_path=GICv3_Group1NS_ICC_IAR1_EL1 (see bsp/qemu_virt/gic.rs)
irq-latency: delivery_ticks min=0 mean=479 p99=1749 max=1812
irq-latency: delivery (representative mean) ticks=479 ns~=7664
irq-latency: wake_to_thread_ticks min=125 mean=324 p99=500 max=5563
irq-latency: wake_to_thread (representative mean) ticks=324 ns~=5184
irq-latency: logger=async_uart_queue (idle drains); no per-sample UART in IRQ path
irq-latency: VERDICT=COMPLETE
```

## Parsed summary (QEMU only)

| Run | samples | delivery p99 (ticks) | wake_to_thread p99 (ticks) |
| --- | --- | --- | --- |
| 1 | 64 | 1500 | 812 |
| 2 | 64 | 1625 | 687 |
| 3 | 64 | 1749 | 500 |
