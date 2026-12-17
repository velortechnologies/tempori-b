# Boot shell VFS v1

The synchronous SDK resolves paths component by component (including before
..), carries an inherited 255-byte absolute cwd via opaque SVC 12/13 state,
and dispatches read_at and read_dir through vfs::Backend. The static mount
table reserves /bird and exposes sysfs at /bird/sys; do not package a duplicate in RAMFS. Boot RAMFS
remains the root and only executable backend. There is no writable VFS,
runtime mount API, descriptor layer or separate filesystem server.
Raw RAMFS operations remain available; this is not a security sandbox.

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
