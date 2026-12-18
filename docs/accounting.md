# Scheduler and IRQ accounting v1 · QEMU virt SMP

Built into the QEMU SMP profile. The dynamic supervisor reads all records;
other dynamic callers may only read thread stats inside their own process.
Bare CPUs have no records exposed (error 8), not even fictitious zeros.
No periodic sampling, IPI requests, remote TCB reads or new timer deadlines.
No global locks on the accounting **write** path. Inspect still uses its
normal transaction for authorization, stable IDs and safe EL0 copy-out.
Readers retry a sequence snapshot at most eight times, then return 2 (busy).
Sample each row independently, not as a system-wide consistent instant.

    use tempori::inspect;
    let a = inspect::scheduler(1)?;
    let timer = inspect::irq(1, 30)?;
    let t = inspect::thread_stats(pid, tid)?;
    let run_ns = inspect::ticks_to_ns(t.cpu_ticks, timer.frequency);

All times here are CNTPCT ticks. Take wrapping differences before converting
with CNTFRQ (Hz); init/IRQ records include startup checks. Counters are
cumulative, never reset by reads. Reaping invalidates a TID. CPU scheduling
time begins at the first accounting point on each PE. The first dynamic
decision continues the same CPU totals, not the same static thread identity.
For utilization use delta busy / (delta busy + delta idle) after initialization.
This measures residency, not instruction cycles. Includes kernel and interrupt
work; IRQ handler time overlaps and must not be added to residency.
Static slot zero counts as idle (including CPU0 housekeeping). Dynamic idle
is the WFI context. CPU totals span static and dynamic scheduling; individual
thread timing is for the versioned dynamic directory only.

## SVC 26 records

Same output as [inspect v1](inspect.md): x8 op, x0/x1 keys, x2 writable
private buffer of 64 bytes. Errors 2 busy, 3 bad key/buffer, 8 denied.

* 96 (cpu,0) busy ticks, idle ticks, context switches, involuntary switches
  away from runnable non-idle tasks, runnable including current, blocked
  including held, peak runnable, sample counter. Counts are from the most
  recent local scheduling decision. Neither an unproductive timer tick nor
  a blocking syscall is a preemption.
* 97 (cpu,INTID) CPU, INTID, count, total ticks, maximum ticks, CNTFRQ,
  timer INTID, mail SGI INTID. Direct buckets 0..1023, including 1023 for
  spurious IAR. QEMU virt currently uses timer 30 and SGI 1. Measures the
  Rust IRQ dispatch path from before IAR to after EOI/DIR (early return on
  spurious), including scheduling but excluding vector assembly, switch tail
  and statistics publication. Not assertion-to-entry latency.
* 98 (pid,tid) running ticks, ready wait ticks, dispatches onto CPU, actual
  preemptions, explicit yield calls, PI priority increases, sample counter,
  state (0 off/held/blocked/done, 1 running, 2 ready). Starts at scheduler
  admission, not remote request time. Includes the in-progress interval.
  A thread that yields and retains the CPU records a yield but no new start.
  PI counts observed upward effective-priority changes, not temporary stop
  priority. Previous op 67 still tracks RR slice expiration.

The cost is fixed: eight cache-aligned CPU banks including 1024 IRQ rows each
plus 16 aligned thread rows = 259 KiB BSS. Per-row atomics and ordered clock
reads have nonzero execution cost. No hard-RT overhead guarantee from QEMU.
No jitter histograms, deadline accounting or automatic reset in this version.

## Reproduction on development host

    cargo test --locked -p kernel --lib
    python3 scripts/dynamic-smoke.py 10
    python3 scripts/bare-smoke.py
    python3 scripts/aspace-smoke.py 1
    python3 scripts/ram-smoke.py
    python3 scripts/smp-pair.py
    just test-smp

EL0 checks include a sleeping peer, held slot reuse, six runnable entries,
bounded live reads of a FIFO peer, real timer/SGI, RR, PI, invalid identities
and access checks. Host tests use synthetic clocks including wrap, concurrent
readers, an interrupted publisher and controlled IRQ durations.
