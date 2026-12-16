# Scheduled process pools v1 · AArch64 QEMU virt

Run `./run smp=3 user=proc` or `just test-process`. The demo starts
/sbin/procd and reserves two /sbin/pltest slots (one local, one remote).
Use shared CPUs 1 and 2. CPU0 is housekeeping.

For ordinary boot, `procroot=0 job=1:/sbin/procd job=2:/sbin/service`
requires a compatible service ELF packaged in RAMFS. Job 0 gets the
non-transferable supervisor authority; listing another image there gives
that image the same authority. Each subsequent job reserves one pinned
runner for its exact approved RAMFS path. The default procd supervises
the first such path, exits on success and retries nonzero exits or faults
at most three times. Policy is in EL0. The boot shell does not run procd.

The kernel owns the slots, not the service policy. Up to three children
depending on placement. No new address space allocation at spawn: a
validated immutable ELF is reloaded into a dormant slot, with a cleared
stack and fresh private heap. The first 8 bytes at startup are the u64
argument (little endian). Existing one RX page and one stack page limit.
No migration. No arbitrary untrusted executables.

## SVC 26 / tempori::process

x8 op; x0 result, x1 error: 0 success, 2 busy, 3 invalid or stale,
6 timeout, 7 cancelled, 8 denied. Deadlines are absolute monotonic ns.

* 50 spawn(path,len,arg,signal_target=0) -> PID. Low two bits slot,
  high bits generation. Never wrap. A nonzero target gives this child
  signal-only access to that exact generation, not kill or reap.
* 51 kill(pid) posts a nonmaskable stop. Wait for completion before reuse.
* 52 wait(pid,deadline) returns and reaps once: exit code low 32 bits,
  1<<32 fault, 2<<32 killed. Deadline zero polls. Timeout does not reap.
* 53 signal(pid,bits) coalesces pending bits and wakes a matching wait.
* 54 wait_signal(mask,deadline) consumes only selected bits; zero deadline
  polls. No asynchronous user handlers, signal counts or POSIX semantics.
* 55 pid() gives child identity, zero for supervisor.

State: free -> starting -> running -> cleaning -> done -> free.
Stop can win before cleaning. EL0 timer or mailbox SGI can redirect a
spinning child to the fixed kernel exit continuation. A child sleeping
inside the kernel checks stop on wake. Issuer exit stops remaining children.
Teardown releases heap mappings and ends ASID use before done. Pending
bits and delegated authority do not carry over. Legacy static IPC and
capability calls are denied in pool mode: their TaskIds are not generation
aware. Integration with capd and generation-aware packet IPC is pending.
