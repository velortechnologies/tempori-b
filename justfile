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

# Pi 5 one-shot flash rite: `PI5_REMOTE_OBJCOPY=1`, default `PI5_HOST` (docs lab), `PI5_I_WILL_FLASH_SDA=1`,
# `PI5_CMDLINE_MODE=<first-arg>`, serial gate for known harness modes. Extra `just` args are ignored (mode = first word only).
# Examples: `just flash test-ipc`  |  env: `PI5_HOST`, `PI5_SMOKE_TIMEOUT`, `PI5_RELEASE=1` / `RTOS_KERNEL_RELEASE=1`.
flash *args:
    #!/usr/bin/env bash
    set -euo pipefail
    if [[ $# -lt 1 ]]; then
        echo 'usage: just flash <mode>   e.g. just flash test-ipc' >&2
        echo '  known gates: test-ipc, test-hard-realtime-smoke, test-hard-realtime-ipc, test-irq-latency' >&2
        echo '  other modes: merge mode= into cmdline; serial = standard Pi5 banner check' >&2
        exit 1
    fi
    MODE="$1"
    export PI5_HOST="${PI5_HOST:-root@10.90.1.120}"
    export PI5_REMOTE_OBJCOPY=1
    export PI5_I_WILL_FLASH_SDA=1
    export PI5_CMDLINE_MODE="$MODE"
    unset PI5_EXPECT_TEST_IPC PI5_EXPECT_TEST_HARD_REALTIME_SMOKE PI5_EXPECT_TEST_HARD_REALTIME_IPC PI5_EXPECT_TEST_IRQ_LATENCY PI5_CMDLINE_MINIMAL_BARE_METAL PI5_MIRROR_STANDARD_KERNELS 2>/dev/null || true
    case "$MODE" in
        test-ipc)
            export PI5_EXPECT_TEST_IPC=1
            export PI5_SMOKE_TIMEOUT="${PI5_SMOKE_TIMEOUT:-60}"
            ;;
        test-hard-realtime-smoke)
            export PI5_EXPECT_TEST_HARD_REALTIME_SMOKE=1
            export PI5_SMOKE_TIMEOUT="${PI5_SMOKE_TIMEOUT:-120}"
            ;;
        test-hard-realtime-ipc)
            export PI5_EXPECT_TEST_HARD_REALTIME_IPC=1
            export PI5_SMOKE_TIMEOUT="${PI5_SMOKE_TIMEOUT:-120}"
            ;;
        test-irq-latency)
            export PI5_EXPECT_TEST_IRQ_LATENCY=1
            export PI5_CMDLINE_MINIMAL_BARE_METAL=1
            export PI5_MIRROR_STANDARD_KERNELS=1
            export PI5_SMOKE_TIMEOUT="${PI5_SMOKE_TIMEOUT:-120}"
            ;;
        *)
            export PI5_SMOKE_TIMEOUT="${PI5_SMOKE_TIMEOUT:-60}"
            ;;
    esac
    exec python3 scripts/pi5-full-rite.py

# Pi 5 IPC lab (meeting ipc-pi5): same as `just flash test-ipc`.
pi5-full-rite-ipc:
    just flash test-ipc

# Pi 5 + `rt-1-metrics-and-claims`: same as `just flash test-hard-realtime-smoke`.
pi5-full-rite-rt-smoke:
    just flash test-hard-realtime-smoke

# Same, IPC handoff latency harness: `just flash test-hard-realtime-ipc`.
pi5-full-rite-rt-ipc:
    just flash test-hard-realtime-ipc

# Pi 5 + RT-3a IRQ latency harness: `just flash test-irq-latency` (release + `PI5_EXPECT_TEST_IRQ_LATENCY`).
pi5-full-rite-irq-latency:
    just flash test-irq-latency

# RT-3a: three release flashes + captures; appends raw serial to `docs/pi5-irq-latency.md`. Needs `PI5_HOST` + flash ack + optional `PI5_REMOTE_OBJCOPY=1`.
pi5-irq-latency-evidence:
    #!/usr/bin/env bash
    set -euo pipefail
    export PI5_RELEASE="${PI5_RELEASE:-1}"
    export RTOS_KERNEL_RELEASE="${RTOS_KERNEL_RELEASE:-1}"
    python3 scripts/pi5-irq-latency-evidence.py

# RT-3a: three QEMU `mode=test-irq-latency` serial captures → `docs/rt3a-irq-latency-qemu-reference-runs.md` (**not** Pi evidence).
collect-rt3a-qemu-reference:
    python3 scripts/collect-rt3a-qemu-reference.py

# Serial-only: expect harness output (board must already boot that `mode=`; long capture).
test-pi5-rt-smoke:
    PI5_EXPECT_TEST_HARD_REALTIME_SMOKE=1 python3 scripts/pi5-smoke.py

# Serial-only: `mode=test-irq-latency` wire check (flash cmdline first via `just flash test-irq-latency`).
test-pi5-irq-latency:
    PI5_EXPECT_TEST_IRQ_LATENCY=1 python3 scripts/pi5-smoke.py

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
