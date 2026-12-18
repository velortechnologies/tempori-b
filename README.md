# Temporis — stage 0 (QEMU `virt`, aarch64)

Hard-real-time path **stage 0**: EL1 kernel, **vector table**, **GPR IRQ frame**, **GICv3** +
**generic timer**, **PL011** proof (`'.'` every tick). Built in **Rust (2024 edition)** with a
`no_std` **`kernel`** crate.

## Requirements

- Rust stable with `rustup target add aarch64-unknown-none-softfloat`
- `qemu-system-aarch64` (Homebrew: `brew install qemu`) for the smoke script
- Optional: [`just`](https://github.com/casey/just) for recipes

## Run (manual)

```sh
cargo build -p kernel --target aarch64-unknown-none-softfloat
qemu-system-aarch64 -M virt,gic-version=3 -cpu cortex-a72 -nographic \
  -kernel target/aarch64-unknown-none-softfloat/debug/kernel
# optional: `-append 'mode=test-timer'` (or `test-scheduler`, `regular`)
```

With `just`: `just boot-debug` (debug ELF) or `just boot` (release). Pass kernel args after the recipe — they become QEMU `-append`, e.g. `just boot-debug mode=test-timer`.

Default **`mode=regular`**: boot lines plus ASCII **Nucleus paratus** banner (`kernel/res/nucleus_banner.txt`). **`mode=test-timer`**: dots from idle (not the IRQ handler). **`mode=test-scheduler`**: A/B/`T=` demo threads.

## Tests

```sh
cargo test -p kernel          # host-side lib tests
just test                     # adds QEMU smoke when QEMU is available
```

## Docs

- `AGENTS.md` — machine scope, test entrypoints, GIC/timer doctrine.
- `docs/stage-0.md` — memory map, boot flow, IRQ contract.

### development host console (AArch64 via QEMU TCG on x86_64)

Run `./run-bird` for Bird Shell, `./run-bird user=init` for the EL0 init greeting or `./run-bird mode=test-scheduler` for
continuous A/B/T output. Exit with Ctrl+A, then x. Use an unprivileged account with Rust, Cargo, Python 3 and QEMU on PATH.
No hardware KVM acceleration for this cross-architecture guest.

### Bird Shell (QEMU virt, EL0 prototype)

The launcher packs both Rust ELFs in RAMFS and directly starts /bin/bsh
instead of /sbin/init by default. Try `ls`, `ls /bin`, `ls /etc`, or
`ls /sbin`. Backspace edits a line; Ctrl+D on an empty line returns to
kernel boot, not the host. Exit QEMU with Ctrl+A then x.

This is still the single trusted, non-preemptible boot path. Input polls
the PL011 before scheduler startup. Native SVC 26 adds x8=7 (one input byte)
and x8=8 (directory entry: x0/x1 path, x2 index, x3/x4 stack buffer).
Result: name length with bit 16 marking a directory, 0 at EOF, or negative
errno. Local bindings: userspace/tempori.rs. Run python3 scripts/bsh-smoke.py.

### Environment and external commands

Bird Shell handles only cd [path], NAME=value and unset NAME internally.
Everything else, including ps, ip, start, restart and enable, runs as a
separate EL0 executable via PATH or an explicit path. Board-specific tools
are packaged in /bin for the corresponding image. Update the kernel and
RAMFS together: console requests are authorized per executable.
Try NAME=Bird, env, unset NAME, PATH=/missing:/bin,
ls /bin, unset PATH, /bin/ls /etc, PATH=/bin. Assignments are exported
automatically; no quoting, whitespace in values, or variable expansion yet.
Explicit paths and nonempty PATH entries can be relative to the working directory.
The shell builtin cd [path] defaults to /; failed changes leave cwd intact.
Try cd /etc, ls, cat hostname, cd .., cat etc/hostname. cat concatenates
one or more files verbatim; no stdin mode yet.
Shell changes live for this session; every child inherits a private copy.

Native SVC 26 operation 9 is synchronous spawn_wait: x0/x1 specify the
executable path and its byte length, x2 and x3 point to argv and environment
blocks (256 bytes each, NUL-separated, zero-padded). At program entry x0
points to both blocks consecutively above SP. Each launch uses a [private multi-segment address space](docs/address-spaces.md). There is one reusable child slot, no recursive
spawning, preemption, or general POSIX process model. Boot code is trusted.

Each child inherits its own working directory index, independent of env.
SVC 26 operations 10 (chdir) and 11 (read_at) take path pointer/length
in x0/x1. read_at takes offset, writable user buffer and capacity in
x2..x4 and returns at most 256 bytes per call, zero at EOF or negative errno.

### Optional RT benchmarks

Default builds omit the latency harness and its 100,000-sample buffer.
For manual builds of mode=test-hard-realtime, test-hard-realtime-smoke
or test-hard-realtime-ipc, pass --features rt-bench to cargo build.
The QEMU boot and smoke scripts and the Pi 5 build helper select it
automatically for these modes. Prebuilt images must already include it.

### Static SMP (AArch64 QEMU virt, GICv3)

    ./run-bird smp=4 isolated=2 dedicated=3
    ./run-bird smp=8 isolated=2-4,6 dedicated=5,7 mode=test-scheduler
    just test-smp

The launcher passes the same CPU count to the DTB builder and QEMU. It
enables Cargo feature `smp` for 2–8 CPUs. With no arguments ./run-bird starts eight
CPUs and then enters bsh on CPU0. Use ./run-bird smp=1 user=bsh for the small
single-CPU shell. Ctrl+D hands CPU0 to its scheduler. smp=probe is the older
two-PE mailbox test, not the scheduler mode.

CPU0 owns the console, external interrupts and the existing IPC broker.
The kernel accepts dense Aff0 IDs only. CPU0 stays shared. Duplicate,
overlapping and out-of-range role assignments stop boot. Each secondary
has a boot stack, an IRQ stack, two static job stacks, its own run queue,
timer PPI and GIC redistributor. The SMP build reserves all seven sets
regardless of the requested count. No migration or cross-CPU queue writes.

* shared: accepts unbound or explicitly pinned jobs.
* isolated: accepts only jobs pinned to this CPU.
* dedicated: at most one explicitly pinned job, plus idle when it sleeps.

Startup verifies timer preemption and affinity on each secondary. Dedicated
CPUs instead verify a 20 ms quiet interval without timer ticks and one
deadline wake. With no competing job, the local timer is programmed for
the earliest finite deadline or disabled. CPU0 keeps periodic ticks in
test modes. Only shared secondary CPUs receive mailbox SGI 1; isolated and
dedicated CPUs poll during the bounded self-test. Each CPU exchanges 256
full packets with CPU0 before its test job sleeps. A failed check halts boot.

    ./run-bird smp=3 user=pi
    ./run-bird smp=8 isolated=2 dedicated=3 user=pi-fault
    python3 scripts/smp-pair.py

    ./run-bird smp=2 user=preempt
    ./run-bird smp=2 user=local
    ./run-bird smp=3 user=gone
    ./run-bird smp=3 user=quad
    ./run-bird smp=4 job=3:/sbin/init

The optional user demos replace /sbin/init with a trusted test ELF.
pi and pi-fault exchange 1000 numbered words across CPU1 and CPU2.
pi-fault also checks a CPU2 write fault on RX text. preempt runs an
infinite loop without syscalls and a witness on CPU1. The witness waits
for a lower-EL timer interrupt on the spinner before exiting. The spinner
continues until QEMU is stopped. local exercises two tasks on CPU1;
gone checks exit notification. quad runs two independent pairs on CPU1
and CPU2 with 256-byte packets, including a failed short read and retry.

    ./run-bird smp=3 user=contract
    ./run-bird smp=3 user=donate
    ./run-bird smp=3 user=cycle
    ./run-bird smp=3 user=load
    python3 scripts/smp-contract.py 10

For scheduled jobs, peer IPC now requires an explicit grant=I:J per
direction. observe=I:J, cancel=I:J and prio=I:P select lifecycle access,
wait cancellation and base priority. See [SMP-15…20](docs/native26-smp.md)
for deadlines, inherited priority, ASIDs and test limitations.

Repeat job=CPU:/absolute/path to pin up to four trusted ELFs from the
initrd. CPU0 is reserved; a secondary has two slots (one on dedicated).
Do not combine job= with user= or mode=. Task IDs start at zero in
argument order, not CPU order. The regular job barrier opens after ready.
Each image needs the native scheduled ABI and a static AArch64 ET_EXEC; bsh and its synchronous children still use a
different boot ABI. See [the ABI notes](docs/native26-smp.md).

Static EL0 jobs are preemptible, not general Linux processes. No FP/SIMD
context, migration, hotplug, dynamic task reuse, device passthrough or
hardware RT guarantees. Do not boot untrusted images. Pi 5 SMP is not qualified. ODROID-N2 has a separate six-core
scheduler probe, not the scheduled QEMU EL0 ABI. QEMU TCG validates behavior, not physical timing.

### Memory

See [MM-1…12](docs/memory.md) for the DTB-backed virt frame allocator, kernel
heap, per-CPU caches, independent RT slots and scheduled EL0 heap ABI.
Run `just test-mm` or `./run-bird smp=3 user=heap` on the QEMU development host.

### IPC capabilities

See [capd and the scheduled ABI](docs/caps.md). Run `./run-bird smp=3 user=caps`.

### Process pools

See [lifecycle and native signals](docs/process.md). Run `./run-bird smp=3 user=proc`.

Native process status and PID-scoped channels: `just test-bird` ([ABI](docs/process.md#generation-safe-channel-and-native-proc-view)).

### Scheduler v2 and dynamic processes (opt-in)

See [dynamic EL0](docs/dynamic.md), [native threads SDK](docs/threads.md), [shared memory](docs/shm.md) and [introspection](docs/inspect.md). Run `just test-dynamic` or `./run-bird smp=3 dynroot=/sbin/dyninit`. Static and boot-shell profiles remain available.

[Independent bare CPU role and boot payloads](docs/bare.md) (QEMU virt SMP).

[Scheduler and IRQ accounting](docs/accounting.md) via `tempori::inspect`.

[Driver SDK v1: EL0 PL011, IRQ and coherent DMA tests](docs/drivers.md).

[Ethernet II, ARP, IPv4 ICMP/UDP Echo and the EL0 VirtIO Net driver](docs/network.md): `./run-bird smp=3 user=net`.

[Boot VFS and sysfs](docs/vfs.md) · [Bare SDK and boot links](docs/bare.md)

[Unified boot and service control](docs/unified.md): `./run-bird smp=3 user=unified` · [IPC v2](docs/dynamic.md)
