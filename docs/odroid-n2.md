# ODROID N2+ first boot (2026-12-16)

Build with RTOS_BOARD=odroid-n2 and a separate CARGO_TARGET_DIR; release kernel,
aarch64-unknown-none-softfloat. Convert ELF to raw Image with aarch64-linux-gnu-objcopy -O binary.
This is a fixed-address experiment, not a general boot image. On cmod3 the running
Linux 7.0.14-48-tempori-rt1 kexec_file_load chose 0x01a80000, not 0x80000.
Always verify the loaded physical entry against ELF _start before executing.
Do not install this over Linux. No ramdisk support on this board yet.

Image SHA256 2042996f332ac546284b31c54bcc44709225ef633aecba722fd56f3e99e5f2c7
with mode=test-scheduler reached EL1 via kexec, using inherited AO UART at 115200.
The cortex-a72 banner is the compiler target, not a CPU identification.
Observed A/B/T=175724ms then A/B/T=176725ms. Subsequent capture silent.
Sustained scheduler operation and timer IRQ delivery are NOT verified.

## TODO: cmod3 physical SMP bring-up

- [ ] First reproduce the silent UART after two A/B/T cycles on one CPU.
  Capture UART before kexec, verify Image placement, recovery and Linux return.
  Compare timer PPI, scheduler and UART progress counters; require 60 s of
  continuous progress before enabling secondaries. Keep the SD unchanged.
- [ ] Read the live DT: CPU MPIDRs and types, PSCI conduit, GIC-400 and timer.
  Map logical IDs explicitly; do not assume dense Aff0 or GIC target bits.
- [ ] Enable one secondary with PSCI CPU_ON, private stacks, coherent MMU
  mappings, vectors, GICv2 CPU interface and local timer. Bound startup waits.
- [ ] Bring up all six CPUs; verify affinity, targeted SGIs and no mailbox
  SGIs on isolated/dedicated CPUs. Try A53 housekeeping and A73 RT placement.
- [ ] Exercise scheduling and TaskId IPC. Port initrd and EL0 mappings before
  the two-process pi demo. Measure jitter under load and save serial traces.

## cmod3 physical SMP diagnostic, 2026-12-16 (not qualified)

Base ddb1eee. Build odroid-n2 with --features smp, mode=test-scheduler only.
Re-check physical placement on every boot: these three kexec_file_load runs
used 0x01680000, NOT the earlier 0x01a80000. Never boot a mismatch.
DT: SMC, MPIDRs 0,1,100,101,102,103 (hex), GIC-400 PPI30.
Diagnostic identity mapping, not a general memory layout or EL0 configuration.
CPU0 runs A/B/T for >=60 s before attempting sequential PSCI CPU_ON.
The first image still polled from idle. The two PPI-only runs reached
22106 and 22109 IRQs respectively, then printed CPU_ON 1 status=0.
No worker acknowledgement. No further CPU0 serial progress, even the
500 ms stage diagnostic did not print. CPU2-5 never requested.
Do not infer secondary execution from firmware success.
Next: independent UART byte at secondary entry before stack/EL transition;
park secondary before GIC init, check primary progress, then enable in stages.
Jetson /root/tx-arm/bird16{a,b,c}.log. Last raw image SHA256
9a1f1dbe2d729b1bd008b6f814c54e1efb06486dbf6c875f563ed2d173eb8c04.

## cmod3 six-core bring-up (2026-12-16)

The deferred bring-up also went silent BEFORE CPU_ON (bird16d, 11 samples,
T=178514ms). Do not attribute loss of serial progress to CPU1 alone.
For mode=test-scheduler with smp, run the staged secondary handshake after
sched::init with CPU0 IRQs masked, before dispatch. Early UART markers
may interleave. Per secondary: MMU -> local GIC -> timer setup -> scheduled
worker with checked MPIDR and local IRQ progress. The worker sleeps 10 ms.
Only the boot PE reports aggregate counts; a silent console cannot tell
whether secondary workers stopped.

Jetson /root/tx-arm/bird16e.log, raw Image SHA256
9aa2009cf5415b63fe4bf74fde16b14667771cf9e469ce0f77e3e30f05ccd13b.
All five secondary jobs reported phase 4. 99 consecutive samples over
98.002 s, every counter increased. Last: T=178206ms, IRQ counters
36066 39244 39236 39224 39216 39204. UART then silent for 26 s before
manual recovery. PASS six-core bring-up; FAIL 120 s soak. Next separate
UART silence from CPU0 scheduler stalls with independent secondary
heartbeat. Compare absolute counter and wall time across repeated boots.
No claim of full physical IPC, EL0, isolation or long-run stability.

## 2026-12-16: physical scheduler rollover retest

The previous implementation added the low and high words instead of
weighting the high word by 2^32. At 24 MHz monotonic time therefore went
from 178956970625 ns to 41 ns. Convert the entire u64 via u128 instead.
A time-only warm kexec reached ready at 20158.695711 s but emitted no
A/B/T. Also remove an undeclared x0 write in CNTP rearm. The subsequent
run used a fresh power cycle; the warm-start issue is not isolated.

Jetson /root/tx-arm/bird16-time.log (second Temporis boot), 24 MHz,
mode=test-scheduler, SMP, physical entry 0x01680000, Image SHA256
64cafa67ed4f6f82352b3ff71d86e6249b175a2d1bedf4bff5e34d51d668a537.
158 consecutive T samples, 52174..209178 ms, including 178177 -> 179177.
One IRQ row at 172177 ms interleaved with A; other complete rows show
progress on all six CPUs. Last captured counts: 57797 62844 62832 62824
62816 62804. PASS 120 s scheduler and first low-word rollover, not a
long-term RT qualification. Linux stays on SD; kexec test only.

## HAL selection

One RTOS_BOARD chooses the Rust HAL, image header and linker script together:
qemu-virt (default), rpi5 or odroid-n2. Unknown names fail the build.
Cargo features are additive capabilities, not mutually exclusive boards.
Use RTOS_BOARD=odroid-n2 cargo build --locked --release -p kernel --target aarch64-unknown-none-softfloat --features smp
for the six-core diagnostic. Omit smp for single-core builds.

kernel::hal re-exports the selected board. kernel::bsp remains a compatible
alias. Board modules are hal::{odroid_n2,rpi5,qemu_virt}; only the chosen
module is compiled. Pi 5 and N2 share hal/gic400.rs, not UART or address
constants. N2 PSCI and the scheduler handshake live in hal/odroid_n2/smp.rs
and compile in the kernel binary as board_smp, not in the host library.
