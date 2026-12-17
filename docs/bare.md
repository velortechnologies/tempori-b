# Bare CPU v1 · QEMU virt SMP

    ./run smp=2 bare=1
    ./run smp=2 bare=1 barejob=1:/sbin/barecheck barewait
    ./run smp=8 isolated=2 dedicated=3 bare=6-7 barejob=7:/sbin/barecheck barewait user=dynamic

bare= accepts secondary CPU numbers and ranges. CPU0 stays housekeeping.
Without a payload the CPU parks. At most one barejob=CPU:/absolute/path
per bare CPU. No scheduled job=, dynamic spawn or thread placement there.
Unlike dedicated, this PE skips scheduler setup, idle, GIC local setup,
mail echo, wakeups and deadline timer tests. IRQ/FIQ masked at EL0 and
EL1; physical and virtual timer controls disabled. No device IRQ routing
in v1. No background statistics. CPU role 4 is inspect::Role::Bare.

CPU0 loads a private ELF from the boot RAMFS before CPU_ON. Its page
tables and frames remain reserved until reset even after return or fault;
the lifecycle test counts them separately. Not a PID or IPC endpoint.
Entry x0 points at a startup block; first LE u64 is the CPU index.
SVC #26 only: x8=26 monotonic ns, 82 CPU id, 6 exit (x0 status).
Unsupported calls return x0=-38, x1=38. Exit or synchronous fault parks
the PE. No restart, scheduler syscalls, I/O, SHM or hotplug. Boot normally
continues without waiting for the payload. Add barewait only for finite
tests: CPU0 waits up to 2 seconds per image and reports exit/fault.

This is software isolation, not a latency guarantee: caches, memory
bandwidth and broadcast TLB maintenance can still affect execution.
The launch wrapper packs barecheck and barefault as test payloads.
Run python3 scripts/bare-smoke.py for parked, masked execution, fault
containment and mixed topology tests; not a physical board benchmark.
