default:
    @just --list

# Host unit tests (`kernel` lib) + optional QEMU smoke (see `scripts/qemu-smoke.py`).
test:
    cargo test -p kernel
    python3 scripts/qemu-smoke.py

# Pi 5 serial-only smoke (NON-DESTRUCTIVE: does not flash SD). UART on mgmt host — set PI5_HOST=root@10.90.1.120. Full flash+test: `just pi5-full-rite`. Pass = stage0 banner on wire (`PI5_REQUIRE_EARLY_WIRE=1` for legacy `012!34` images only).
test-pi5:
    python3 scripts/pi5-smoke.py

# No hardware: `rpi5` kernel cross-build + archived C probe `make probe` (meeting pi-c tests 1+3 dry).
test-pi5-dry:
    RTOS_BOARD=rpi5 cargo build -p kernel --target aarch64-unknown-none-softfloat
    make -C experiments/pi-c-probe probe

# DESTRUCTIVE on management host: flashes /dev/sda1 boot FAT, sha256 chain, enable_uart=1 guard, devboard off/on. Requires PI5_HOST and PI5_I_WILL_FLASH_SDA=1 or PI5_AUTOMATED_RITE=1 (see `docs/pi5.md`). PI5_PROBE_BUILD=1 → probe image + probe serial pass.
pi5-full-rite:
    python3 scripts/pi5-full-rite.py

# Pi 5 IPC lab (meeting ipc-pi5): merge mode=test-ipc into FAT cmdline + serial gate (still needs PI5_HOST + flash ack).
pi5-full-rite-ipc:
    PI5_CMDLINE_MODE=test-ipc PI5_EXPECT_TEST_IPC=1 python3 scripts/pi5-full-rite.py

# Pi 5 + `rt-1-metrics-and-claims`: flash + cmdline + serial gate for microsleep harness (destructive on mgmt host).
pi5-full-rite-rt-smoke:
    PI5_CMDLINE_MODE=test-hard-realtime-smoke PI5_EXPECT_TEST_HARD_REALTIME_SMOKE=1 python3 scripts/pi5-full-rite.py

# Same, IPC handoff latency harness only (`mode=test-hard-realtime-ipc`).
pi5-full-rite-rt-ipc:
    PI5_CMDLINE_MODE=test-hard-realtime-ipc PI5_EXPECT_TEST_HARD_REALTIME_IPC=1 python3 scripts/pi5-full-rite.py

# Serial-only: expect harness output (board must already boot that `mode=`; long capture).
test-pi5-rt-smoke:
    PI5_EXPECT_TEST_HARD_REALTIME_SMOKE=1 python3 scripts/pi5-smoke.py

# Same flash rite as `pi5-full-rite`, but always rebuilds the rpi5 kernel first (`PI5_NO_BUILD=1` for the script). `PI5_RELEASE=1` or `RTOS_KERNEL_RELEASE=1` → `cargo build --release` (matches script ELF path). For `PI5_PROBE_BUILD` / `PI5_IMG`, use `pi5-full-rite` so the script runs `cargo` with the right flags.
flash-devboard:
    #!/usr/bin/env bash
    set -euo pipefail
    export RTOS_BOARD=rpi5
    if [[ "${PI5_RELEASE:-}" == "1" || "${RTOS_KERNEL_RELEASE:-}" == "1" ]]; then
        cargo build -p kernel --target aarch64-unknown-none-softfloat --release
    else
        cargo build -p kernel --target aarch64-unknown-none-softfloat
    fi
    PI5_HOST=root@10.90.1.120 PI5_I_WILL_FLASH_SDA=1 PI5_REMOTE_OBJCOPY=1 PI5_NO_BUILD=1 python3 scripts/pi5-full-rite.py

fmt:
    cargo fmt --all

# Archived minimal C UART probe (pi-c): raw `experiments/pi-c-probe/probe.img` @ 0x80000.
pi5-c-probe:
    make -C experiments/pi-c-probe probe

# Flash C probe + serial check (`it works`). Needs `PI5_HOST`, `PI5_I_WILL_FLASH_SDA=1` (or `PI5_AUTOMATED_RITE=1`).
pi5-c-probe-flash:
    just pi5-c-probe
    PI5_IMG=experiments/pi-c-probe/probe.img PI5_EXPECT_C_PROBE=1 PI5_FORCE_KERNEL8=1 python3 scripts/pi5-full-rite.py

# Flash normal `rpi5` kernel + dual-baud banner check (`PI5_EXPECT_FERRUM_BANG=1`). Same flesh-ack; add `PI5_REMOTE_OBJCOPY=1` if local objcopy missing.
pi5-ferrum-bang-flash:
    RTOS_BOARD=rpi5 cargo build -p kernel --target aarch64-unknown-none-softfloat
    PI5_EXPECT_FERRUM_BANG=1 PI5_FORCE_KERNEL8=1 python3 scripts/pi5-full-rite.py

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
