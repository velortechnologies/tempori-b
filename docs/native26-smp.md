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
switch restores TTBR0 with the job ASID (see SMP-18 below). The kernel saves the
exception return registers on the task stack before a nested blocking
SVC. No live remote page-table mutation.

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
| 19/20 | try/block receive bytes | stack or heap VA in, length out | capacity |

One inline slot per ordered pair. Words are eight little-endian bytes.
An invalid destination does not consume the packet. Drain pending data
before reporting peer exit. Success means queued, not acknowledged.
The local scheduler checks source readiness with IRQs masked before
sleep. SGI 1 wakes matching shared waiters; isolated/dedicated jobs
instead recheck after a 50 us timer sleep (not a latency guarantee).
Legacy blocking receive has no deadline; use 21/22 for bounded waits.

## SMP-15 to SMP-19: static EL0 jobs on QEMU virt

Only the scheduled native SVC 26 ABI uses these extensions. x8 selects
the call. For 21–25, x1 supplies the peer TaskId and returns status.
Errors 6 timeout, 7 cancelled, 8 denied, 9 cycle, 10 no pending wait
extend the existing statuses; ignore x0 on error.

| x8 | Operation | Inputs beyond x1 | Output x0 |
|---|---|---|---|
| 21 | timed receive word | x3 absolute monotonic ns | word |
| 22 | timed receive bytes | x0 stack or heap VA, x2 capacity, x3 absolute ns | length |
| 23 | cancel another job's current wait | none | 0 |
| 24 | inspect peer | none | lifecycle state |
| 25 | join until deadline | x0 absolute monotonic ns | terminal state |
| 26 | read monotonic clock | no peer | ns |
| 27 | own effective priority | no peer | 0..9 |

**SMP-15.** Deadlines bound waiting, not availability: a queued packet
wins over expiry; an empty queue on a completed peer reports peer exit.
An expired empty live receive returns timeout. No timeout or cancellation
consumes the pending packet. Cancellation atomically marks an active
wait, not a future wait or the whole task. Between polling intervals
a cancellation may return 10. A successful cancellation wins before
the next dequeue. Shared receivers use SGI plus the earliest timer;
isolated and dedicated receivers recheck at min(deadline, now+50 us).
Join uses the latter polling strategy on all roles. These are timer
requests, not guaranteed maximum latencies.

**SMP-16.** prio=I:P gives TaskId I a base priority of 1..9 (higher wins,
default 0). At each secondary scheduling decision, runnable tasks are
compared at the maximum priority donated along all active receive and
join chains. Equal levels rotate. No cross-CPU run queue writes or
immediate remote preemption guarantee. Donation ends on edge removal;
an accepted cancel stops donation. One CAS graph handles four jobs,
including multi-hop inheritance and cycle rejection. A ready packet
can cut a stale receive edge but not a join. This is IPC inheritance,
not a general mutex protocol. Starvation under strict priorities remains
possible.

**SMP-17.** Explicit job= launches deny peer access unless granted at
boot. Repeat grant=I:J to allow I to send to J and J to receive from I;
cancel=I:J authorizes I to interrupt a wait of J; observe=I:J permits
status/join by I on J. No implied reverse grants. IDs are single decimal
digits within the configured set. Bad endpoints, self grants, duplicate
priorities or malformed fields reject the policy. Built-in user demos
use fixed policies. Trusted images only: not a security sandbox.

**SMP-18.** Jobs have fixed roots with non-global EL0 leaves and
distinct 8-bit ASIDs (TaskId+1). ASID 0 remains for kernel/legacy
roots with local invalidation. Before terminal publication the owner
switches to the default root, issues TLBI ASIDE1IS and completes DSB ISH
and ISB. This covers retirement, not concurrent live remap, ASID
rollover or dynamic recycling. Demo SVCs check the active ASID.

**SMP-19.** State 0 prepared, 1 started (including waiting), 2 clean exit,
3 contained RX write fault, 4 nonzero exit or other failure. On a
terminal observation x2 returns the exit argument, zero for faults;
declare x2 clobbered for 24/25. Join is repeatable and non-consuming.
Boot-static IDs, code and stack persist; private heap frames are reclaimed. A terminal peer
cannot accept a new send; previously queued packets can be drained.
There is no dynamic spawn/kill API.

## SMP-20: reproducible checks

Run `just test-smp20`: cargo test --locked -p kernel, just test-smp, python3 scripts/smp-pair.py,
then python3 scripts/smp-contract.py 10. The last suite starts six QEMU
guests per pass. It checks timeout/cancel and access denial on shared
and isolated roles, cyclic waits, four-job load and cross-CPU priority
donation against a runnable competitor. The guest records 32 deadline
expirations per contract boot and 512 round trips per load boot. RTT is
guest elapsed time including scheduling and two clock reads. Report
min/mean/max and peak-to-peak spread; TCG is not an RT qualification.

### development host, 2026-12-16 · QEMU TCG evidence

Base 67f321d with this change. A first quad run failed on 8 PEs with
CPU2 isolated. A deterministic host test reproduced a stale cycle
decision when a peer completed its wait during a readiness check.
Validate the negative decision by CAS too. After correction: 10/10
targeted quad repeats, 75 host tests, SMP smoke including RT/IPC,
27 pair-suite boots and 60/60 contract boots passed.

Under load (two competing tasks, 10 x 512 exchanges), guest RTT
min/mean/max was 0.398/2.259/5.804 ms, overall spread 5.406 ms.
20 contract boots each requested 32 timed word waits; largest reported
overshoot 269472 ns. The overshoot statistic also includes an expired
byte receive. Not a hardware bound. Pi 5 and N2 base/SMP builds checked;
physical validation and extended hardware soak remain open.

Scheduled heap calls 30–32 and per-job memory teardown: [memory](memory.md).
