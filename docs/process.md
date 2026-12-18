# Scheduled process pools v1 · AArch64 QEMU virt

Run `./run-bird smp=3 user=proc` or `just test-process`. The demo starts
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
depending on placement. Each activation loads a fresh [private address space](address-spaces.md) into a dormant runner. The first 8 bytes at startup are the u64
argument (little endian). Image size is bounded by the stack and guard.
No migration. No arbitrary untrusted executables.

## SVC 26 / tempori::process

x8 op; x0 result, x1 error: 0 success, 2 busy, 3 invalid or stale,
6 timeout, 7 cancelled, 8 denied. Deadlines are absolute monotonic ns.

* 50 spawn(path,len,arg,signal_target=0) -> PID. Low two bits slot,
  high bits generation. Never wrap. A nonzero target gives this child
  signal-only access to that exact generation, not kill or reap.
* 60 spawn_with_stack(path,len,arg,minimum_pages) -> PID. 1..64, no signal delegation.
* 51 kill(pid) posts a nonmaskable stop. Wait for completion before reuse.
* 52 wait(pid,deadline) returns and reaps once: exit code low 32 bits,
  1<<32 fault, 2<<32 killed, 3<<32 LOAD_FAILED (allocation failure before entry). Deadline zero polls. Timeout does not reap.
* 53 signal(pid,bits) coalesces pending bits and wakes a matching wait.
* 54 wait_signal(mask,deadline) consumes only selected bits; zero deadline
  polls. No asynchronous user handlers, signal counts or POSIX semantics.
* 55 pid() gives child identity, zero for supervisor.

State: free -> starting -> running -> cleaning -> done -> free.
Stop can win before cleaning. EL0 timer or mailbox SGI can redirect a
spinning child to the fixed kernel exit continuation. A child sleeping
inside the kernel checks stop on wake. Issuer exit stops remaining children.
Teardown releases heap mappings and ends ASID use before done. Pending
bits and delegated authority do not carry over.

## Generation-safe channel and native proc view

Run `just test-bird` or `./run-bird smp=3 user=bird`. The latter runs /sbin/bird
as the supervisor instead of procd. The ordinary procd still does not launch
capd automatically.

* 56 info(pid) returns state in bits 0..7 (1 starting, 2 running, 3 stopping,
  4 done, 5 cleaning) and pinned CPU above bit 7. Self or supervisor only.
  Running means live, not necessarily on CPU. Supervisor PID is zero.
* 57 entry(slot) resolves a supervisor-visible occupied slot to its full
  PID, including unreaped children. Not an atomic snapshot across calls.
* 58 authorize_issuer(pid) designates one live child as the pool issuer.
  The supervisor must trust this child: it can issue for all live peers.
  Reap the issuer before replacing it.
* Pool 40..44 use full PIDs for owner, destination, source and copy recipient.
  Nonblocking one-word channels only; no static TaskId IPC or blocking
  packet waits in pools. E1 empty, E2 busy (including gate contention on
  reap; retry wait), E3 stale, E8 denied. Issuer exit disables access.
  A nonblocking guard serializes operations with reap. Before FREE, drain
  both inbox directions and retire every handle touching that slot, including
  all copies. Issuer reap retires all handles. Handle generations never reset.
* Pool capd takes a fixed destination PID as spawn argument. Signal bit 0
  requests a send-only handle for PID 0, delivered via try_recv(issuer_pid);
  bit 1 stops the issuer. Bounded by 16 handle slots including reply channel.
  Static capd mode uses the original control channel.
* tempori::bird::read(path, buf) resolves /bird/proc/self/status and
  /bird/proc/<decimal-pid>/status into caller storage (80 bytes suffice).
  Returns byte count or error (5 short buffer; ignore partial output).
  No VFS mount, shell cat support, Linux /proc, /bird/sys or /bird/dev yet.
