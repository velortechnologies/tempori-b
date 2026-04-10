default:
    @just --list

# Host unit tests (`kernel` lib) + optional QEMU smoke (see `scripts/qemu-smoke.py`).
test:
    cargo test -p kernel
    python3 scripts/qemu-smoke.py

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
