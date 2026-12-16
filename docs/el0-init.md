# First EL0 boot probe (QEMU virt only)

Run `just test-el0`. The test builds userspace/init/main.rs independently,
packs it as /sbin/init into the RAMFS image and passes user=init to the kernel.
Default boots still only validate the synthetic ELF.

One static ET_EXEC, one RX PT_LOAD (at most 4 KiB) at 0x100000000,
two unmapped pages, then one private RW/NX stack page. Only the trusted
test image is supported. Single-shot before the scheduler, IRQs masked,
no preemption or execution budget. This is not a general process sandbox.
The root is switched back after exit or synchronous fault; page-table pool
allocations are boot-lifetime. Only CPU0 may enter.

EL0 SVC #26: x8=5 writes x1 bytes from x0 (one valid page, at most 256),
x8=6 exits with status x0. Other requests return -ENOSYS. The EL1 IPC
dispatcher is not reachable through this gate. Smoke checks rejection of
kernel pointers, a stack-based write, normal exit, and a second run with
a deliberate EL0 write to RX code (level 3 permission fault). Both must
return to the kernel ready marker.
