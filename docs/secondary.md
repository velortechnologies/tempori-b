# Primary / secondary split (AArch64 SMP, v1)

The role is independent of CPU number. CPU0 runs primary boot policy.
main.rs prepares the secondary slots before primary scheduled jobs.
bootstrap.rs brings up PEs by PSCI (QEMU) or firmware spin table (Pi 4).
A bare PE takes the secondary branch after identity MMU and MPIDR/EL
checks, before primary::enter, sched::bind, local GIC or worker setup.
All other PEs use primary. Scheduled process, IPC and accounting code
previously named secondary now lives under primary.

## What runs on a bare PE

The Rust handoff in secondary.rs passes state, completion, launch words,
kernel root, CPU ID and online flag to secondary_entry. The private EL1
stack is set up before entry. The self-contained .secondary page contains
its own VBAR, parked loop, address-space switches, EL0 entry, SVC and
fault return. It never calls back into primary. CPU0 stores the launch
words (root, entry PC, SP) before publishing RUN with release ordering.
After acquire the PE may use those words until it restores the kernel
root, invalidates translations and releases completion. CPU0 must not
reclaim the image based on the DONE diagnostic alone. Unexpected EL1
exceptions fail-stop locally; no recovery guarantee from such faults.

Only SVC #26 operations 6 (exit), 26 (time in ns), 82 (CPU) are accepted.
No scheduling, IPI handler or periodic work on the payload path.
IRQ/FIQ stay masked. Masking is not proof of no pending interrupt.

## Payload

Use tempori-bare-sdk as a path dependency, without tempori. The run
script also supports direct rustc builds, including bareio and barecheck.
The entry receives a two-word block (CPU, shared VA). Construct Bare
once with unsafe Bare::from_start. Keep both contiguous 4 KiB pages
alive. Page 0: announcement, heartbeat and cooperative stop. Page 1:
32 x u64 commands (0), 32 x u64 events (1), eight-word image (2),
mailbox (3). Channel directions are a protocol, not hardware enforcement.
The ordinary OS client retains grant, attach and control. Both sides
compile the same atomic queue primitives. See userspace/bareio/main.rs.

## Change control, not a certificate

Run scripts/check-secondary.sh with the project rustc, AArch64 target
and GNU cross binutils. It checks the listed sources, independently
assembles a relocation-free 4096-byte runtime into
target/secondary-check/secondary.bin, and compares it against three
linked images. The rt-bench variant must actually change primary text.
Review both SHA manifests as controlled inputs; never auto-update on
a mismatch. They are not signatures or a verified boot chain.

The binary hash covers ONLY the PE runtime page. The source manifest
is a review aid, not a transitive dependency closure. Primary boot still
initializes the platform and supplies the DTB, topology and RAMFS.
The CPU0 image loader, A/B lifecycle, shared ELF parser, allocator,
tables, PE startup and bare applications are not part of that page.
Compiler, firmware, physical mappings, configuration and payload binaries
must be tracked separately. Primary remains privileged at EL1. No claim
of isolation from a defective EL1, DMA or resource contention. A safety
profile needs independent review of these dependencies and interference,
including restart and lock policy, on the actual hardware.
