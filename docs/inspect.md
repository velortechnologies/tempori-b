# Kernel introspection v1 · dynamic EL0, QEMU virt

Read-only control plane. No allocations or formatting in the kernel.
One record per transaction, **not** a frozen snapshot: priorities, states,
memory counts and mappings can change between reads. No remote TCB access.
Only supervisor thread 0 can enumerate processes via op 57, inspect other
processes or read global memory. All threads can query system and their
own group. No delegation yet. See [scheduler and IRQ statistics](accounting.md) for ops 96–98. No VFS changes.

```rust
use tempori::{inspect, process};
let sys = inspect::system()?;
let me = process::pid()?;
let info = inspect::process(me)?;
for entry in inspect::mappings(me) {
    let range = entry?;
    // range.base is a VA, not a dereference or lifetime guarantee.
}
```

SVC #26: x8 operation, x0 full PID (zero for 90/91), x1 selector or
zero, x2 writable private 64-byte buffer. Returns x0=64, x1=0 or
x0=0 and x1=2 (space not published/closing), 3 (absent, stale, invalid
or bad buffer), 8 (denied). Eight little-endian u64 words; spare words zero.

* 90 system: ABI, ns since RAM init, CPU count, roles (one byte per CPU:
  boot=0/shared=1/isolated=2/dedicated=3), directory capacity, kernel
  package major, minor, patch.
* 91 memory: page bytes, DT RAM bytes, initial allocatable and current
  free physical pages, kernel arena pages in use, live cache slots,
  SHM object and data page counts. Counters overlap; do not sum them.
* 92 process: PID, lifecycle, pinned CPU, CPU grant mask, thread records
  including leader and unreaped workers, held, base and effective priority.
  Supervisor can select shared CPUs beyond its initial grant mask.
* 93 thread by directory slot: TID, PID, lifecycle, CPU, base, effective,
  held, detached. SDK thread(pid,tid) checks the full generation too.
  Lifecycle: 1 starting, 2 admitted (not necessarily on CPU), 3 exiting,
  4 done. Scan 0..sys.slots, skipping absent entries.
* 94 space: PID, small heap free bytes, live extent pages, SHM grants
  including owner, mapped SHM data pages. An unmapped grant is not a map.
* 95 mapping by cursor: next cursor, VA, bytes, ELF flags (R4/W2/X1),
  kind (0 hole, 1 image/main stack, 2 heap, 3 worker stack, 4 SHM, 5 MMIO, 6 DMA).
  Start at zero, process current row then stop on next=0. One L3 per
  call at most; SDK skips holes. Ranges merge contiguous equal permissions
  within a bank. Not allocation boundaries. Guard holes are never reported
  as mapped. Restart a walk if the target changes. Never returns physical
  addresses, object tokens or page contents.

Run python3 scripts/dynamic-smoke.py 5 for SMP, denial, PID/TID reuse,
teardown, worker stack and SHM protection tests.
