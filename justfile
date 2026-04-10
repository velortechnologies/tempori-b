default:
    @just --list

# Host unit tests (`kernel` lib) + optional QEMU smoke (see `scripts/qemu-smoke.py`).
test:
    cargo test -p kernel
    python3 scripts/qemu-smoke.py

# Pi 5 serial-only smoke (NON-DESTRUCTIVE: does not flash SD). UART on mgmt host — set PI5_HOST=root@10.90.1.120. Full flash+test: `just pi5-full-rite`.
test-pi5:
    python3 scripts/pi5-smoke.py

# DESTRUCTIVE on management host: flashes /dev/sda1 boot FAT, sha256 chain, enable_uart=1 guard, devboard off/on. Requires PI5_HOST and PI5_I_WILL_FLASH_SDA=1 or PI5_AUTOMATED_RITE=1 (see `docs/pi5.md`). PI5_PROBE_BUILD=1 → probe image + probe serial pass.
pi5-full-rite:
    python3 scripts/pi5-full-rite.py

fmt:
    cargo fmt --all

# Cross-build bare-metal kernel (QEMU virt load address in `kernel/linker.ld`).
build-kernel:
    cargo build -p kernel --target aarch64-unknown-none-softfloat

# Interactive QEMU: PL011 serial on your terminal (`-nographic`). Ctrl+A X or Ctrl+C to quit.
# Extra recipe args become QEMU `-append` (e.g. `just boot-debug mode=test-timer`).
# Env: QEMU_AARCH64, QEMU_MACHINE, NO_BUILD=1 to skip rebuild.
boot-debug *kernel_args:
    python3 scripts/qemu-boot.py {{ kernel_args }}

# Same as `boot-debug` but `cargo build --release` and the release ELF (see `RTOS_KERNEL_RELEASE` in `qemu-boot.py`).
boot *kernel_args:
    RTOS_KERNEL_RELEASE=1 python3 scripts/qemu-boot.py {{ kernel_args }}
