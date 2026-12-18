# Raspberry Pi 5 IRQ latency evidence

This document is the analysis ledger for `mode=test-irq-latency` on Raspberry Pi 5.
Keep raw captures local and publish only aggregate results.

## Control decision

RT-3a is a measurement task first. Do not tune the IRQ, logging, or scheduler
paths until the Pi 5 evidence is captured and reviewed.

Required evidence per run:

- kernel git hash and build profile
- Raspberry Pi firmware / boot notes from `pi5-full-rite[scroll-evidence]`
- `cmdline.txt` mode proving `mode=test-irq-latency`
- counter frequency and timer path lines from serial
- IRQ/FIQ routing line from the harness
- raw serial block through `irq-latency: VERDICT=COMPLETE`
- parsed `delivery_ticks` and `wake_to_thread_ticks` min / mean / p99 / max

## Current harness constraints

- Pi 5 sample cap is 512 samples per boot.
- QEMU sample cap is 64 samples per boot.
- The Pi 5 `mode=test-irq-latency` path omits idle `svc #26, x8=2` polling, so samples
  should come from the timer PPI path.
- The harness records `CNTP_CVAL_EL0`, `CNTPCT_EL0` at IRQ entry, IRQ exit, and
  thread resume. It prints after completion; there is no per-sample UART in the
  IRQ path.
- The current condition is an idle-timer measurement: one sleeping measurer plus
  the timer/scheduler path, not a loaded scheduler stress profile.

## QEMU reference bundle (not Pi)

Run `just collect-rt3a-qemu-reference` for local CI comparison only. Emulation is not a hardware measurement.

| QEMU ref run | samples | delivery p99 (ticks) | wake_to_thread p99 (ticks) |
| --- | --- | --- | --- |
| 1 | 64 | 1500 | 812 |
| 2 | 64 | 1625 | 687 |
| 3 | 64 | 1749 | 500 |

## Acceptance policy

Default RT-3a evidence is 512 samples x 3 release-mode Pi 5 runs unless the
Enginseer orders a separate code patch to raise `SAMPLE_CAP`.

The conclusion must use one of these states:

- pass against a predeclared worst-case budget
- fail against a predeclared worst-case budget
- no hard-realtime claim because no budget was declared before measurement

## Lab commands (Omnissiah’s rite)

Single flash + serial gate (destructive on management host `PI5_BOOT_PART`, default `/dev/sda1`):

```bash
export PI5_HOST=root@…
export PI5_I_WILL_FLASH_SDA=1   # or PI5_AUTOMATED_RITE=1 in trusted CI
export PI5_REMOTE_OBJCOPY=1     # when local objcopy is missing
just flash test-irq-latency
```

Three release boots, saved to ignored `artifacts/pi5-irq-latency.log`:

```bash
just pi5-irq-latency-evidence
```

Serial-only check after cmdline already contains `mode=test-irq-latency`:

```bash
export PI5_HOST=root@…
just test-pi5-irq-latency
```

## Parsed summary (Pi 5 lab, 2026-04-23)

| Run | samples | delivery ticks min/mean/p99/max | wake_to_thread ticks min/mean/p99/max | notes |
| --- | --- | --- | --- | --- |
| 1 | 512 | 116 / 124 / 147 / 161 | 625 / 637 / 650 / 654 | idle-timer; `kernel8.img` SHA256 `664ad758…` |
| 2 | 512 | 116 / 124 / 151 / 163 | 625 / 637 / 650 / 653 | same image / cmdline |
| 3 | 512 | 115 / 124 / 154 / 160 | 625 / 637 / 651 / 654 | same image / cmdline |
