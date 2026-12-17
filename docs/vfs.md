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

Run ./run smp=8 isolated=2 dedicated=3 user=bsh, then try:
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
