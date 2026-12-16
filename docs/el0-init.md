# First EL0 boot probe (QEMU virt only)

Run `just test-el0`. The test builds userspace/init/main.rs independently,
packs it as /sbin/init into the RAMFS image and passes user=init to the kernel.
Default boots still only validate the synthetic ELF.

See [AS v1](address-spaces.md) for the shared static ELF loader and guard.
The probe executes synchronously on CPU0 with IRQs masked. The private root
and all its frames are released after a normal exit or contained fault.

EL0 SVC #26: x8=5 writes x1 bytes from x0 (at most 256 bytes),
x8=6 exits with status x0. The shell uses additional boot calls. The EL1 IPC
dispatcher is not reachable through this gate. Smoke checks rejection of
kernel pointers, a stack-based write, normal exit, and a second run with
a deliberate EL0 write to RX code (level 3 permission fault). Both must
return to the kernel ready marker.
