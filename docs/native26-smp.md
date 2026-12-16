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
kernel addresses; EL0 uses a separate dispatcher. No Linux ABI yet.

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

## Scheduled EL0 jobs (QEMU SMP, trusted images only)

The normal shell is still synchronous. Scheduled jobs run with IRQ/FIQ
enabled; the IRQ frame contains SP_EL0 at offset 264. A local context
switch restores TTBR0 with local invalidation. The kernel saves the
exception return registers on the task stack before a nested blocking
SVC. No ASID allocation or remote page-table mutation yet.

On entry x0 points at a zero-padded 256-byte path, followed by 256 zero
bytes (test images get a private role block instead). SVC 26 selects
the operation in x8. Ops 5/6 are bounded console write (may return
-EAGAIN on contention) and exit. Op 17 returns the current TaskId.
Op 16 is reserved for test instrumentation.

For IPC x1 is the peer TaskId on entry and status on return. Identity is
derived from the CPU-local running slot. Task IDs are boot-static in a
separate namespace from the CPU0 EL1 broker. Status: 0 OK, 1 empty,
2 busy, 3 invalid/self, 4 peer exited, 5 size/address mismatch.

| x8 | Operation | x0 | x2 |
|---:|---|---|---|
| 12 | send word | value | ignored |
| 13/14 | try/block receive word | result | ignored |
| 18 | send bytes | readable VA | length 0..256 |
| 19/20 | try/block receive bytes | stack VA in, length out | capacity |

One inline slot per ordered pair. Words are eight little-endian bytes.
An invalid destination does not consume the packet. Drain pending data
before reporting peer exit. Success means queued, not acknowledged.
The local scheduler checks source readiness with IRQs masked before
sleep. SGI 1 wakes matching shared waiters; isolated/dedicated jobs
instead recheck after a 50 us timer sleep (not a latency guarantee).
A blocking receive has no deadline if a live peer never sends.
There is no capability filtering or priority inheritance yet.
