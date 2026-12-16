# Memory MM-1 to MM-6 · bounded first implementation

## Scope and ownership

The kernel's identity-mapped, linker-owned BSS provides disjoint backing.
This is not a free-list of all RAM from the device tree. Neither firmware
ranges nor the boot page-table allocator are candidates for reclamation.
The QEMU linker checks the executable/RO window and the first MMU test
frame. The library uses 64-bit bitmaps; a successful claim grants exclusive
access. Release publishes before the next owner's acquire. No bitmap
metadata resides in writable EL0 memory.

* MM-1: 64 contiguous 4 KiB frames (256 KiB payload) shared by large
  allocations and frame leases. First fit; adjacent free bits immediately
  coalesce. A frame lease zeroes the page and releases it on drop. A run
  can fail despite adequate aggregate free space. No swap or compaction.
* MM-2: alloc::boxed::Box and alloc::vec::Vec use the global kernel allocator
  after sched::bind. Layouts aligned above 4096 fail. For recoverable OOM
  use try_reserve/try_reserve_exact; infallible allocation can abort.
* MM-3: eight fixed per-CPU small-object arenas. Up to 1024 bytes use
  contiguous 64-byte units within a 4 KiB arena, then fall back to frames.
  Free finds the owner by address, even on a different PE. Atomic retries
  have no RT bound. Allocation metadata and alignment padding cost extra.
* RT: independent 64 x 64-byte slots per CPU. Reserve an explicit slot
  before the critical loop and keep its lease. A busy/invalid index returns
  None; no search or fallback into the general heap. No hardware WCET claim.

## MM-4/5: scheduled EL0 only (QEMU virt, smp)

The synchronous shell ABI is unchanged. Before entering a job, the kernel
leases one private frame. No frame means failed start (state 4). Relative
to 0x1_0000_0000: code +0 RX, heap +0x1000 RW/NX non-global, +0x2000
unmapped guard, +0x3000 stack. Not a general Linux process ABI.

| SVC 26 x8 | Inputs | x0 result |
|---|---|---|
| 30 | x0 size 1..4096, x1 power-of-two alignment 1..4096 | zeroed allocation VA, zero on failure |
| 31 | x0 exact allocation base | 1 freed, 0 invalid |
| 32 | none | free bytes in 64-byte units, not largest run |

EL1 validates the requested byte range for heap console/packet buffers.
Interior and duplicate frees fail; a raw pointer cannot identify stale
ownership after the same address is reused. Free is not a page protection
operation: the task still has access to its own page. EL0 must not assume
freed pointers are valid. On normal exit or a contained fault, clear the
leaf, switch away, finish ASID invalidation, clear metadata and return the
frame before publishing terminal status. Existing static code, stack and
page tables are not reclaimed or reused.

## MM-6: checks

Run just test-mm with the QEMU toolchain on PATH. Host tests exercise
exhaustion, fragmented free space, zeroing, alignment, invalid frees,
cross-thread free and 24,000 allocation cycles over eight threads.
Guest probes use Box, Vec, fallible reservation and RT leases, then run
two pairs at identical user VAs across four jobs (256 packets per job).
The two-job variant deliberately faults on RX code. Both paths leak a
user allocation intentionally, then require zero occupied general frames
and small-object units. These checks do not qualify physical RT latency.

## Rust EL0 allocator

The local workspace crate `tempori` (path `userspace`, no_std) targets
`aarch64-unknown-none-softfloat`. The launcher supplies it via --extern.
For a **scheduled** native process, opt in once at the executable root:

```rust
extern crate alloc;
use alloc::{boxed::Box, string::String, vec::Vec};

#[global_allocator]
static HEAP: tempori::heap::Heap = tempori::heap::Heap;
```

Use `tempori::heap::free_bytes()` for aggregate free space. Prefer
`try_reserve_exact` for fallible growth; a resize can need both the old
and new block. Raw `allocate(size, align)` returns null on failure;
`unsafe release(ptr)` requires exclusive ownership of the live block.
Do not install this allocator in synchronous bsh programs. See
`userspace/heap/main.rs` for the tested allocator and IPC example.
