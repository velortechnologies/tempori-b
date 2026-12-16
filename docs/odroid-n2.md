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
