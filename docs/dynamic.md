# Scheduler v2 + dynamic processes · QEMU virt SMP

Run `just test-dynamic`. For an ordinary launch, use
`./run-bird smp=3 dynroot=/sbin/dyninit`. The latter runs a **test supervisor**
as the boot-selected trusted root after CPU0 publishes ready; it is not the
default shell, a service manager or VFS boot. The validation mode
`./run-bird smp=8 isolated=2 dedicated=3 user=dynamic` waits for supervisor exit
and full physical-page balance before ready. CPU1 must be shared; the test
supervisor also needs CPU2 shared or CPUs 2/3 reserved and CPU4 shared.
A different scheduled-ABI root may be packaged in the initrd. Never trust
an arbitrary ELF as supervisor. The static job, pool and Pi modes are separate.

## Allocation, context and lifetime

One initial thread per process. The directory has 16 records including
PID 0, not 16 pre-spawned workers. Each launch selects an actual RAMFS ELF,
allocates three contiguous frames for a TCB and 8 KiB EL1 stack, and
publishes it only to the specified shared PE. Image, EL0 stack and heap
are allocated at first dispatch through AS v1. A failure at that point
becomes LOAD_FAILED. Address-space and ASID teardown follow worker drain and precede leader exit;
the owner frees TCB and kernel stack on a **subsequent** exception after
switching away, then publishes DONE. Reap clears both channel directions.
Root shutdown requests stop and drains remaining children. No migration.
PIDs encode slot in low 4 bits with a non-wrapping generation, unlike
the static process pool. Runtime limits include fixed mailbox and heap
metadata. Workers share their leader’s ASID; see [native threads](threads.md).

Context switches retain the normal exception frame and TTBR0, plus eager
q0..q31, FPCR, FPSR, TPIDR_EL0 and TPIDRRO_EL0 save/restore for dynamic
PEs. This is register context, not an ELF TLS loader, pthreads, or SVE.
The kernel still uses soft-float. Other profiles do not enable this code.

## Scheduling

Each PE owns 32 priority buckets. Larger priority wins. At a given level,
EDF uses earliest absolute deadline (relative ns at creation, not resume);
FIFO and RR use infinity. Ties are stable. Voluntary yield rotates equals;
RR rotates after a 1 ms quantum if contested. FIFO has no quantum and can
starve lower priorities. No EDF budget, admission analysis or replenishment.
An empty queue selects the idle WFI context. The next one-shot interrupt is
the earliest sleeper timeout or contested RR slice, otherwise disabled.
Bitmap/head selection is O(1), not the whole scheduler: readiness scans the
bounded directory, insertion/removal can scan a bucket, donation propagates
through at most N edges for N passes. IPC uses a short serialized section.
This is not a hard real-time qualification.

## Dynamic SVC 26 ABI

Use tempori::dynamic and tempori::process. Errors in x1, result in x0.
Only the root can spawn, resume, enumerate, grant kill or reap processes. PID-scoped
channels are bidirectional between root and each child, and optionally
between one child and a named peer selected at launch. These grants are
not static capd handles. A peer can send signals, not grant new rights.

* 61: path pointer/len, u64 argument, config, peer PID or u64::MAX.
  Config: CPU 0..7 (bits 0..7, CPU0 forbidden), priority 0..31 (8..15),
  FIFO/RR/EDF (16..23), held (24), EDF relative nanoseconds (32..63).
  Startup x0 points to the block: first two u64 are argument and peer.
* 62 resume(pid); 51 kill(pid); 52 wait(pid, absolute deadline).
  69 grant_kill(holder, target or u64::MAX) replaces one generation-bound
  right. A holder cannot reap by virtue of this grant.
* 53 signal, 54 wait_signal, 55 pid, 56 info, 57 entry as in pool mode.
* 63 send(pid,word), 64 recv(pid,deadline), 70 send_until(pid,word,deadline).
  One u64 per ordered pair. Already queued payloads remain readable until
  reap. A full nonblocking send returns busy. A blocked send/receive donates
  priority transitively to its peer. Cycles return 9, timeout 6; joins and
  signals do not donate. No POSIX handlers.
* 65 yield, 66 sleep_until, 67 expired RR slices, 68 local timer IRQ count.
  26 monotonic ns, 27 effective priority, 30..33 private heap.
* This profile does not reinterpret static job IPC or pool spawn syscalls.

## Acceptance

The paired test drives 4 waves of 15 held children, alternating PE placement,
stale IDs and full-directory rejection. It exercises FIFO/EDF execution
ordering, RR preemption in a no-syscall assembly loop with FP and TLS
sentinels, a lone FIFO worker without ticks, cross-CPU priority inversion
with a spinning competitor, donation withdrawal, timed mailbox contention,
fault exit, a delegated kill across PID reuse, and root shutdown cleanup.
QEMU validates semantics, not latency on silicon.

## IPC v2

Dynamic SVC 118 / wait_any([Option<Pid>;2], signal_mask, Interrupt, deadline)
returns non-consuming readiness: 1/2 inbox, 4 signal, 8 owned device IRQ,
16/32 peer gone during wait. NONE = u64::MAX. The interrupt argument names a
line ([bpoll](bpoll.md) lists them). A wait without the lease of that device
returns error 8, an unknown line returns error 3. PID generations and channel
access are checked on entry. A peer lost before entry can return error 3.
Timeout 6. Recheck by recv, poll_signal or device wait. No priority donation
for multiplexed waits. Single-peer waits retain donation.
119 / Handle::send_to atomically grants a PID-scoped SHM right and queues
the recipient token, owner only. A full lane returns 2 with no new grant.
This does not transfer privileged device leases or supervisor rights.
