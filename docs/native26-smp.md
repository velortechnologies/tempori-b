# Native gate and initial QEMU SMP probe

The table below describes the trusted EL1 interface. The SVC immediate is decimal 26
(0x1a); x8 selects the operation. This replaces the old SVC 0–4 encoding.
SVC 0 is reserved, not a Linux implementation. Unknown immediates and
selectors return -ENOSYS in x0 in the current EL1 handler.

| x8 | Operation | x0 | x1 |
|---:|---|---|---|
| 0 | yield | ignored | ignored |
| 1 | sleep until | absolute monotonic ns | ignored |
| 2 | idle timer poll | ignored | ignored |
| 3 | IPC send | readable Message pointer | ignored |
| 4 | IPC receive | writable Message pointer | sender task ID |
| 12 | SMP mail send | target CPU | readable Packet pointer |
| 13 | SMP mail receive | source CPU | writable Packet pointer |
| 14 | SMP mail wait | CPU0 (shared secondary caller) | ignored |

Only IPC uses the existing IpcError result codes in x0. Pointers are trusted
kernel addresses; EL0 uses a separate dispatcher. In the pi demo only,
12 sends x0 by value, 13 returns a word or zero when empty and 6 exits.
The peer is fixed by CPU identity. No Linux ABI yet.

## Legacy CPU1 mailbox probe

Run `just test-smp` with QEMU virt, GICv3 and Cortex-A72. The probe is opt-in
via `smp=probe`, independent of the usual `mode=`. The test uses two CPUs,
then one CPU to exercise CPU_ON rejection and subsequent scheduler progress.
Only the tested QEMU topology (MPIDR 1, PSCI CPU_ON via HVC) is supported.
Do not use this as a firmware probe on physical boards.

CPU1 enters at EL1 with its own 16 KiB stack and private fail-stop vectors.
It installs CPU0's completed identity map without zeroing BSS or rebuilding
page tables. Its only work is 10,000 acquire/release mailbox exchanges
with CPU0, after which it parks. This is not a throughput benchmark.
Interrupts stay masked on CPU1. CPU0 runs the normal scheduler after the probe.

## Static SMP

For `smp=N` use the static SMP section in the [README](../README.md).
This is a separate PSCI entry point with per-PE TPIDR_EL1, IRQ stacks,
run queues, GICv3 redistributors and CNTP. Unlike the probe, it keeps
secondary CPUs running. Only CPU0 owns the broker and logging ring.
Secondary EL1 SEND/RECV calls return ENOSYS for broker operations 3 and 4.
Operations 12–14 use independent one-packet directed lanes. See the README
for polling, role restrictions and the optional EL0 pair test.
