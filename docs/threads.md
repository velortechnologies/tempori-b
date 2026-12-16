# Native threads v1 · QEMU virt, dynamic profile

One scheduler context per thread, not a userspace fiber. The initial thread
owns the process. Its TID equals its PID; workers have distinct generation
IDs in the same 16-entry system-wide directory. DONE joinable contexts
consume an entry but no stack pages. There are not 16 workers per process.
The leader owns the ASID, code, writable segments, mappings, heap and child
membership. An individual TCB owns the EL1 stack, registers, signals, IPC
lanes, scheduling parameters, deadline and blocking state. No migration.
This does not change the boot shell, pool or static task ABI.

## SDK

```rust
use tempori::thread::{Builder, Policy, Mutex};
static TOTAL: Mutex<u64> = Mutex::new(0);

fn example(cpu: u8) -> Result<u64, u64> {
    let step = 7u64;
    let h = Builder::new().cpu(cpu).priority(1)
        .policy(Policy::RoundRobin).stack_size(32768)
        .spawn(move || {
            *TOTAL.lock().unwrap() += step;
            42u32
        })?;
    h.join()
}
```

Only leaders spawn and manage workers. Default CPU is 1; pass
`thread::cpu()?` for the calling CPU. Ordinary processes may use RR at or
below their base priority, on their own CPU and additional shared CPUs
authorized by the supervisor via `thread::grant_cpu(pid,cpu)` before
process resume. Supervisor threads may also use FIFO and EDF. CPU0,
isolated and dedicated PEs reject dynamic placement. Worker threads
cannot exercise supervisor authority. Intra-group `dynamic::send/recv`
and signals use **TID**, not PID. Process wait and kill reject worker IDs.

The closure must be FnOnce + Send + 'static and normally returns () or u32.
Its startup record uses the native heap, not a required global allocator.
A suspended worker retains that allocation until entry. `resume` releases it
to run; `cancel` also unholds and sets a persistent cooperative request.
Check `thread::cancelled()`; an interrupted wait returns 7. No implicit
stack unwinding. `join_until` takes absolute monotonic ns; timeout 6 leaves
the handle usable, success consumes the status. Normal status is a u32,
fault is process::FAULT. Detach explicitly for automatic reaping. Dropping
an unjoined handle alone does not detach. Leader exit/fault/kill stops and
drains remaining workers before AS teardown, including held workers and
preempted EL0 loops. Thread faults do not roll back shared data.

Each worker gets a zeroed 4–256 KiB stack rounded up by pages (16 KiB
default), 16 bytes reserved at the top for startup, unmapped guard below,
and a separate L3 at 4 GiB + (2 + slot) * 2 MiB. The stack and L3 currently
require a contiguous run. EL1 uses 8 KiB plus one TCB page. Switching saves
FP/SIMD and TLS registers, not an ELF TLS implementation. Stack unmap and
ASID shootdown precede frame return. Kernel stack release and DONE occur
on a later exception after switching away. Same-process stacks are not
isolated from one another.

## SVC 26 additions

* 71(entry, arg, config, stack_pages) -> TID. Config as in 61. Entry must
  be aligned RX. The initial x0 points at the argument word on the stack.
* 72(tid, deadline) join, 73(tid) detach, 74(tid) cancel, 75(tid) resume.
* 76 current TID, 77 cancellation flag. 55 still returns process PID.
* 78(address, expected, deadline) wait on aligned writable AtomicU64;
  79 PI wait (expected = owner TID + 1); 80(address, count) wake.
  Compare and enrollment are serialized with wake. Mismatch 2; timeout 6.
  Keys are group-local virtual addresses; keep the word alive through wait.
  Retry the predicate after waking. Nonrecursive Mutex uses acquire/release
  CAS/store and wakes all on unlock. Owner death while locked returns 4
  rather than stealing the lock. No robust recovery or fairness guarantee.
* 81(held_pid, cpu) grant, 82 current CPU.

No pthread ABI, general thread creation by workers, hard-RT bounds or
priority ceiling protocol. Mapping changes, heap calls and futex enrollment
currently share the dynamic transaction lock. No asynchronous cancellation
of Rust code other than forced whole-process termination.

Run `just test-dynamic`. The real EL0 programs exercise join deadlines,
shared counter and concurrent allocations, TID reuse, targeted delivery,
PI and withdrawal, guard fault, detach, CPU grants and teardown. QEMU
checks page balance before reporting lifecycle success.
