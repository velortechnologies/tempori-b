# Boot shell VFS v2

The bsh profile loads /sbin/vfsd once before the first prompt. Its EL0
address space and mount state persist until shell exit. It always mounts
/bird/sys and /bird/proc read-only, without fstab. RAMFS stays the root
and only executable backend. Reserve /bird in the image. No runtime mounts.

CPU0 enters the server synchronously with a fresh stack entry per request,
not a scheduled worker. On boot failure the shell does not start. If a
request faults the endpoint fails closed. SVC 120/121 deliver list/read
requests and 122 returns a bounded reply. Neither side receives the other's
pointers. The SDK maintains cwd and checks intermediate paths via RPC.
Raw RAMFS access remains available; this is not a security sandbox.

    ls /bird
    ls /bird/proc
    cat /bird/proc/self/status
    cat /bird/proc/2/status

Boot procfs lists session-local IDs: 1 shell, 2 server, 3+ the currently
active synchronous child (monotonic, not reused). self denotes the caller.
Status describes the instant of servicing the request. These are not
scheduler PIDs or capabilities. The separate scheduled bird::read ABI
is unchanged; this view does not enumerate dynamic tasks.

Tests: python3 scripts/bsh-smoke.py [--single | --isolated]

Run ./run-bird smp=8 isolated=2 dedicated=3 user=bsh, then try:
    ls /bird/sys
    cat /bird/sys/cpu/2
    cat /bird/sys/memory/free_pages
    cat /bird/sys/irq/timer_cpu0
    cat /bird/sys/processes/dynamic_slots_used
    cat /bird/sys/drivers/leases

The boot shell is not a dynamic supervisor. It uses a narrow read-only
numeric projection (SVC 14), not the privileged dynamic inspect ABI.
Names, directory traversal and text formatting all live in EL0. Data is
sampled per read, not a consistent snapshot. CPU0 timer may be zero while
the shell owns CPU0. Process and device counts refer to the dynamic profile,
not shell children. /bird/sys/bare is described in bare.md.

### Native devfs
vfsd mounts /bird/dev at the same time as /bird/sys and /bird/proc,
including profiles with no devices. No fstab. The RAMFS /dev is unrelated.
Directory enumeration queries the userspace registry via the synchronous
console bridge (40); an absent registry means an empty directory.
Device nodes are typed endpoints, not regular files for cat.

In the Pi 4 devfs profile, devinit holds the single live registry. It
accepts REGISTER|id only from the held/granted i2cd PID after hardware init.
On supervised exit or restart it removes the record. The scheduled client
uses the SDK's canonical path parser and OPEN|id IPC to the same registry,
not the synchronous shell ABI. Only the launched imuread is serviced in v1.
PID0 binds that client once to the live driver via numeric SVC 129; no path
or device lookup occurs in the kernel. Transactions then use direct IPC.
See pi4.md for profile, limitations and the positive/negative hardware test.
