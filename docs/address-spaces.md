# AS v1: private EL0 images on QEMU virt

Both boot (init, bsh, synchronous children) and scheduled EL0 use the same
static ELF64 little-endian AArch64 ET_EXEC loader. Trusted RAMFS images
only. A structural probe of the initrd is not permission to execute it.
The execution parser accepts at most 32 program headers; PT_LOAD plus
NULL, NOTE, PHDR and optional non-executable GNU_STACK. No PT_INTERP,
dynamic linking, relocation, TLS, lazy paging or automatic stack growth.

## Layout (4 KiB pages)

* [0x100000000, 0x100200000): page-disjoint RX, R/NX and RW/NX PT_LOADs,
  then at least one unmapped guard page, then private RW/NX stack. The
  aligned entry instruction must be entirely file-backed RX. File offsets
  and VAs must agree modulo page size and p_align. Zero BSS and page padding.
* Stack ends at 0x100200000, initial SP and x0 at top minus 512. GNU_STACK
  memsz rounded up; zero or absent means 4 pages. Supervisor SVC 26 op 60
  (x0 path, x1 length, x2 argument, x3 minimum pages 1..64) selects at
  least that many pages via tempori::process::spawn_with_stack. Maximum
  64 pages including startup data. Legacy op 50 retains signal delegation.
* Scheduled heap now lives in a separate L3: 0x100201000 small arena and
  [0x100204000, 0x100400000) growth. Use allocator calls, not fixed addresses.
* Private leaves are non-global and PXN. Syscall image buffers cross page
  boundaries only after checking both leaves and write permission for
  destinations. Heap buffers still require a live allocation.

## Ownership

One contiguous four-frame allocation holds the L1, L2 and two L3s.
Private pages are separate physical allocations. A failed partial load
releases all acquired frames. Boot restores TTBR0 and invalidates locally;
a pinned task switches away and invalidates its ASID across the shareable
domain before the owner releases tables and frames. No roots are retained
for dormant runners. Allocation, clearing and teardown are not bounded RT
operations. The supervisor still owns only the preconfigured process slots.
See docs/process.md for result encoding.

## Acceptance

Run `just test-aspace` with the AArch64 toolchain and QEMU. The child
executes a function longer than 4 KiB, checks data, BSS and independent
writes at identical VAs, and sends a cross-page buffer to the console.
The test checks exception classes, fault status and addresses for RX and
RO writes, instruction fetch from RW and RO, and both stack guards.
The supervisor launches a clean child after the faults. Kernel checks
the final physical page balance.

The last smoke boot uses DT reserved-memory to leave only 48 free pages.
An otherwise valid 64-page stack request must return LOAD_FAILED via wait;
a fresh default-size child must then succeed and restore the initial count.
The isolated bsh test uses smp=8 isolated=2 dedicated=3 user=bsh. It tests
the synchronous boot ABI, not a mounted BirdFS.
