# Bare CPU v1 · QEMU virt SMP

    ./run-bird smp=2 bare=1
    ./run-bird smp=2 bare=1 barejob=1:/sbin/barecheck barewait
    ./run-bird smp=8 isolated=2 dedicated=3 bare=6-7 barejob=7:/sbin/barecheck barewait user=dynamic

bare= accepts secondary CPU numbers and ranges. CPU0 stays housekeeping.
Without a payload the CPU parks. At most one barejob=CPU:/absolute/path
per bare CPU. No scheduled job=, dynamic spawn or thread placement there.
Unlike dedicated, this PE skips scheduler setup, idle, GIC local setup,
mail echo, wakeups and deadline timer tests. IRQ/FIQ masked at EL0 and
EL1; physical and virtual timer controls disabled. No device IRQ routing
in v1. No background statistics. CPU role 4 is inspect::Role::Bare.

CPU0 loads a private ELF from the boot RAMFS before CPU_ON. Its page
tables and frames remain reserved until replacement or reset;
the lifecycle test counts them separately. Not a PID or IPC endpoint.
Entry x0 points at a startup block; first LE u64 is the CPU index.
SVC #26 only: x8=26 monotonic ns, 82 CPU id, 6 exit (x0 status).
Unsupported calls return x0=-38, x1=38. Exit or synchronous fault parks
the PE. No automatic restart, scheduler syscalls, generic SHM or hotplug. Boot normally
continues without waiting for the payload. Add barewait only for finite
tests: CPU0 waits up to 2 seconds per image and reports exit/fault.

This is software isolation, not a latency guarantee: caches, memory
bandwidth and broadcast TLB maintenance can still affect execution.
The launch wrapper packs barecheck and barefault as test payloads.
Run python3 scripts/bare-smoke.py for parked, masked execution, fault
containment and mixed topology tests; not a physical board benchmark.

## Boot link v1 (supersedes the no-SHM limitation above)

    ./run-bird smp=4 bare=3 barejob=3:/sbin/bareio user=bsh
    cd /bird/sys/bare/3
    cat name version state channels heartbeat
    python3 scripts/bare-link-smoke.py  # run on the development host

The bareio demo is a synthetic loop, not a motor driver. Each assigned
bare image pins three extra frames: metadata, data and an L3 at L2 bank
49. The second startup u64 is the EL0 VA. Metadata is writable only by
the bare side. Name (1..24 ASCII identifier bytes) and numeric version
are published once, independently of the heartbeat. State reports image
lifecycle only; "running" is not a health guarantee. The shell reads
bounded metadata via SVC 14; the bare loop does not call the kernel.

In dynamic mode a trusted supervisor uses bare::grant(cpu,pid) (116)
on a held leader, then resumes it. Client::attach(cpu) (117) maps the
pair NX once. One client per CPU and one CPU per client. Teardown unmaps
and releases its L3 and lease; bare keeps running. Use the same boot
arguments with dynroot=/sbin/broot instead of user=bsh to test restart.

Fixed channels in one mutually trusted RW data page, not per-channel ACLs:
0 commands to bare and 1 events from bare (32 u64 SPSC slots each,
Acquire/Release, busy=2), 2 bare-to-client image (eight u64, single
attempt sequence validation), 3 client-to-bare latest u64 mailbox.
No allocation or wait in the data path. Client restart preserves queued
messages and latest values; protocols requiring replay protection must
supply their own epoch/sequence. No watchdog, automatic recovery, or
real-time latency guarantee. Never use demo values to authorize motion.

## Lifecycle v1 (QEMU virt / bsh)

    ./run-bird smp=4 bare=2-3 barejob=2:/sbin/bareio barelock=2 user=bsh
    barectl status 2
    barectl load 3 /sbin/bareio
    barectl start 3
    barectl status 3
    barectl load 3 /sbin/barecheck
    barectl restart 3
    cat /bird/sys/bare/3/state
    cat /bird/sys/bare/3/staged
    cat /bird/sys/bare/2/locked

Boot ordering is unchanged: CPU0 loads barejob ELF before CPU_ON of
that PE. Unassigned bare PEs park in WFE; CPU0 publishes work with SEV.
barelock=2,3 requires distinct boot-assigned bare CPUs. Until reboot
it denies every lifecycle mutation, including after exit/fault. It does
not prevent the payload itself from exiting or faulting.

Synchronous SVC 123 belongs only to the bootstrap shell child whose
image is the immutable RAMFS /bin/barectl. Trusted local shell only.
Not a transferable dynamic capability; dynamic and bsh modes are exclusive.
Load validates an absolute RAMFS ELF and prepares a fresh address space
and channel pair. Failed loads preserve both slots. Start requires an
inactive PE. Restart selects staged if present, otherwise rebuilds active
from RAMFS. Neither successful publication nor ELF validation implies
application readiness. No automatic rollback or retained third image.

Stop requests set metadata word 6. Bare::stop_requested() is optional.
The demo exits cleanly; real code must quiesce hardware before exit.
CPU0 waits up to 250 ms. A timeout does NOT withdraw the request, start
another image, or reset the PE. A delayed exit can still occur. Check
status before issuing another command. The running PE never takes a
management IRQ. A fresh program gets fresh channels, unlike restarting
a scheduled client. No platform forced-reset implementation.

Run python3 scripts/bare-lifecycle.py for a locked boot PE alongside
runtime replacement, fault recovery, memory and uncooperative-stop tests.
