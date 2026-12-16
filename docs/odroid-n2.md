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
