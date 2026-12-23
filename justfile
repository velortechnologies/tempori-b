default:
    @just --list

# Host unit tests (`kernel` lib) + optional QEMU smoke (see `scripts/qemu-smoke.py`).
test:
    cargo test -p kernel
    python3 scripts/qemu-smoke.py

# Pi 5 serial-only smoke (NON-DESTRUCTIVE: does not flash SD). UART on mgmt host — set PI5_HOST=user@board-host.example. Full flash+test: `just pi5-full-rite`. Pass = stage0 banner on wire (`PI5_REQUIRE_EARLY_WIRE=1` for legacy `012!34` images only).
test-pi5:
    python3 scripts/pi5-smoke.py

# No hardware: `rpi5` kernel cross-build + archived C probe `make probe` (meeting pi-c tests 1+3 dry).
test-pi5-dry:
    RTOS_BOARD=rpi5 cargo build -p kernel --target aarch64-unknown-none-softfloat
    make -C experiments/pi-c-probe probe

# DESTRUCTIVE on management host: flashes /dev/sda1 boot FAT, sha256 chain, enable_uart=1 guard, devboard off/on. Requires PI5_HOST and PI5_I_WILL_FLASH_SDA=1 or PI5_AUTOMATED_RITE=1 (see `docs/pi5.md`). PI5_PROBE_BUILD=1 → probe image + probe serial pass.
pi5-full-rite:
    python3 scripts/pi5-full-rite.py

# Pi 5 fast loop: cross-build rpi5 kernel → `scp`/objcopy on `PI5_HOST` → write FAT kernel slot + merge
# `mode=<mode>` into `cmdline.txt`. **No** UART capture or serial pass (see `PI5_SKIP_SERIAL` in
# `scripts/pi5-full-rite.py`). Full lab rite + gates: `just pi5-full-rite` and env `PI5_EXPECT_*` / unset
# `PI5_SKIP_SERIAL`. Requires `PI5_I_WILL_FLASH_SDA=1` or `PI5_AUTOMATED_RITE=1`.
# Examples: `just flash test-ipc`  |  env: `PI5_HOST`, `PI5_RELEASE=1` / `RTOS_KERNEL_RELEASE=1`.
flash mode:
    #!/usr/bin/env bash
    set -euo pipefail
    MODE="{{mode}}"
    export PI5_HOST="${PI5_HOST:?Set PI5_HOST explicitly}"
    export PI5_REMOTE_OBJCOPY=1
    export PI5_I_WILL_FLASH_SDA=1
    export PI5_CMDLINE_MODE="$MODE"
    export PI5_SKIP_SERIAL=1
    unset PI5_EXPECT_TEST_IPC PI5_EXPECT_TEST_HARD_REALTIME_SMOKE PI5_EXPECT_TEST_HARD_REALTIME_IPC PI5_EXPECT_TEST_IRQ_LATENCY PI5_CMDLINE_MINIMAL_BARE_METAL PI5_MIRROR_STANDARD_KERNELS 2>/dev/null || true
    exec python3 scripts/pi5-full-rite.py

# Pi 5 IPC: kernel + `cmdline.txt` with `mode=test-ipc` (no serial capture). Verify: `just test-pi5` + `PI5_EXPECT_TEST_IPC=1`.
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

# RT-3a: three release flashes + captures; stores raw serial under ignored `artifacts/`. Needs `PI5_HOST` + flash ack + optional `PI5_REMOTE_OBJCOPY=1`.
pi5-irq-latency-evidence:
    #!/usr/bin/env bash
    set -euo pipefail
    export PI5_RELEASE="${PI5_RELEASE:-1}"
    export RTOS_KERNEL_RELEASE="${RTOS_KERNEL_RELEASE:-1}"
    python3 scripts/pi5-irq-latency-evidence.py

# RT-3a: three QEMU `mode=test-irq-latency` serial captures → `artifacts/rt3a-irq-latency-qemu-reference-runs.md` (**not** Pi evidence).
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
    PI5_HOST="${PI5_HOST:?Set PI5_HOST explicitly}" PI5_I_WILL_FLASH_SDA=1 PI5_REMOTE_OBJCOPY=1 PI5_NO_BUILD=1 python3 scripts/pi5-full-rite.py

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

# QEMU virt: probe, static CPU roles, timer preemption and affinity.
test-smp:
    RTOS_BOARD=qemu-virt cargo build --locked --release -p kernel --target aarch64-unknown-none-softfloat
    python3 scripts/smp-smoke.py

# QEMU only: run real Rust init at EL0; verify normal exit and RX protection.
test-el0:
    RTOS_BOARD=qemu-virt cargo build --locked --release -p kernel --target aarch64-unknown-none-softfloat
    python3 scripts/el0-smoke.py

# QEMU static SMP acceptance; keep release ELF builds sequential.
test-smp20:
    cargo test --locked -p kernel
    just test-smp
    python3 scripts/smp-pair.py
    python3 scripts/smp-contract.py 10

# Bounded allocators, private EL0 heaps, OOM, fault and exit cleanup.
test-mm:
    cargo test --locked -p kernel
    python3 scripts/mm-smoke.py 10
    python3 scripts/ram-smoke.py

# Scheduled capability lifecycle and RAMFS service.
test-caps:
    cargo test --locked -p kernel caps::
    python3 scripts/caps-smoke.py

# Process pool lifecycle, kill, native notifications and slot reuse.
test-process:
    python3 scripts/process-smoke.py

test-bird:
    python3 scripts/bird-smoke.py

test-aspace:
    cargo test -p kernel --lib elf_aarch64
    python3 scripts/aspace-smoke.py 5
    python3 scripts/bsh-smoke.py --isolated

test-dynamic:
    cargo test -p kernel --lib runqueue
    python3 scripts/dynamic-smoke.py 5

test-bare:
    python3 scripts/bare-smoke.py

test-drivers:
    python3 scripts/driver-smoke.py 3

# Raw USB Mass Storage smoke image (known LBA 0/1 markers) → target/usb-smoke.img
usb-image:
    python3 scripts/qemu-zero2w-usb.py prepare

# QEMU raspi3ap (Zero 2 W stand-in): onboard DWC2 + usb-storage topology probe (paused).
# Env: USB_HUB=1, USB_IMAGE=…, USB_RW=1, QEMU_AARCH64 — see docs/zero2w.md and docs/usb.md.
test-usb-qemu:
    python3 scripts/qemu-zero2w-usb.py probe

# Interactive QEMU monitor for the Zero 2 W USB stand-in (paused; no Tempori guest yet).
qemu-zero2w-usb:
    python3 scripts/qemu-zero2w-usb.py run

# QEMU virt + qemu-xhci + usb-storage topology probe (paused). Profile B — docs/usb.md.
# Env: USB_HUB=1, USB_IMAGE=…, USB_RW=1, QEMU_AARCH64.
test-usb-virt:
    python3 scripts/qemu-virt-xhci-usb.py probe

# Interactive QEMU monitor for virt xHCI USB stand-in (paused; topology only).
# Guest boot with the same devices: USB_XHCI=1 ./run-bird  (or --usb-xhci).
boot-usb-virt:
    python3 scripts/qemu-virt-xhci-usb.py run

# Aggregate USB smoke: smoke image + raspi3ap DWC2 topology + virt xHCI topology.
# Optional Zero HAL boot probe: USB_TEST_ZERO2W=1 just test-usb
# Prints PASS/FAIL per step; exits non-zero if any required step fails.
test-usb:
    #!/usr/bin/env bash
    set -uo pipefail
    FAILED=0
    run_step() {
        local name="$1"
        shift
        echo "==> ${name}"
        if "$@"; then
            echo "PASS: ${name}"
        else
            echo "FAIL: ${name}"
            FAILED=1
        fi
    }
    run_step usb-image just usb-image
    run_step test-usb-qemu just test-usb-qemu
    run_step test-usb-virt just test-usb-virt
    if [[ "${USB_TEST_ZERO2W:-}" == "1" || "${USB_TEST_ZERO2W:-}" == "true" || "${USB_TEST_ZERO2W:-}" == "yes" ]]; then
        run_step test-zero2w just test-zero2w
    else
        echo "SKIP: test-zero2w (set USB_TEST_ZERO2W=1 to enable)"
    fi
    if [[ "${FAILED}" -ne 0 ]]; then
        echo "test-usb: FAILED"
        exit 1
    fi
    echo "test-usb: PASS"

# Host USB e2e: BOT markers vs bot.rs, virt + raspi3ap topology probes, missing-device break-check.
test-usb-e2e:
    python3 scripts/qemu-usb-e2e.py

# Guest xHCI ops bring-up: USB_XHCI=1 ./run-bird smp=2 user=usb → usbd caps + run banners.
# Env: QEMU_USB_XHCI_TIMEOUT (default 45), STRICT_QEMU=1, QEMU_AARCH64.
test-usb-xhci-ops:
    python3 scripts/qemu-usb-xhci-ops.py

# Guest BOT READ(10) LBA0 via qemu-xhci + usb-storage: greps `usbd: bot sector0 OK`.
# Env: QEMU_USB_BOT_TIMEOUT (default 60), USB_HUB=1, STRICT_QEMU=1, QEMU_AARCH64.
test-usb-bot:
    python3 scripts/qemu-usb-bot.py

# Same as test-usb-bot with storage behind QEMU usb-hub (USB_HUB=1).
test-usb-bot-hub:
    USB_HUB=1 python3 scripts/qemu-usb-bot.py

# devfs + peer: usbd registers /bird/dev/sda after the MSC probe, blkread checks LBA0, vfsd lists it.
# Virt direct, virt behind usb-hub, a writable medium with a host-side image compare, and a no-storage break-check that must see no sda.
# The Zero 2 W runs the same checks on four cores, with usbd on another core than the IRQ.
test-usb-vfs:
    STRICT_QEMU=1 python3 scripts/qemu-usb-vfs.py
    STRICT_QEMU=1 USB_HUB=1 python3 scripts/qemu-usb-vfs.py
    STRICT_QEMU=1 python3 scripts/qemu-usb-vfs.py --write
    STRICT_QEMU=1 python3 scripts/qemu-usb-vfs.py --break
    TEMPORI_BOARD=zero2w STRICT_QEMU=1 python3 scripts/qemu-usb-vfs.py
    TEMPORI_BOARD=zero2w STRICT_QEMU=1 python3 scripts/qemu-usb-vfs.py --write
    TEMPORI_BOARD=zero2w STRICT_QEMU=1 python3 scripts/qemu-usb-vfs.py --break

# Unplug and replug over QMP: root port, hub, start without a stick, start with a slow stick, Zero DWC2. Compares the images after each run.
test-usb-hotplug:
    STRICT_QEMU=1 python3 scripts/qemu-usb-hotplug.py direct
    STRICT_QEMU=1 python3 scripts/qemu-usb-hotplug.py hub
    STRICT_QEMU=1 python3 scripts/qemu-usb-hotplug.py empty
    STRICT_QEMU=1 python3 scripts/qemu-usb-hotplug.py slow
    STRICT_QEMU=1 python3 scripts/qemu-usb-hotplug.py console
    STRICT_QEMU=1 python3 scripts/qemu-zero2w-usb-hotplug.py

# Guest BOT on every QEMU topology: virt direct, virt behind usb-hub (ports 1 and 3), Zero DWC2 direct.
# A future merge that drops one of the three recipes fails here.
test-usb-guest:
    STRICT_QEMU=1 python3 scripts/qemu-usb-bot.py
    STRICT_QEMU=1 USB_HUB=1 python3 scripts/qemu-usb-bot.py
    STRICT_QEMU=1 USB_HUB=1 USB_HUB_PORT=3 python3 scripts/qemu-usb-bot.py
    STRICT_QEMU=1 python3 scripts/qemu-zero2w-usb-bot.py
    just test-usb-vfs
    just test-usb-hotplug

# Build RTOS_BOARD=rpi-zero2w → target/zero2w-kernel.img and boot on QEMU raspi3ap.
boot-zero2w:
    python3 scripts/qemu-zero2w-boot.py run

# Non-interactive: require stage0 banner + Board: rpi-zero2w + CurrentEL=1 on raspi3ap.
test-zero2w:
    python3 scripts/qemu-zero2w-boot.py probe

# Zero 2 W EL0 + DTB initrd on raspi3ap: greps `zero-el0: hello` (see docs/zero2w-el0.md).
test-zero2w-el0:
    python3 scripts/qemu-zero2w-el0.py

# Zero 2 W EL0 usbinit/usbd + Dwc2 bind (GSNPSID); usb-storage attached, no BOT claim.
test-zero2w-usb-el0:
    python3 scripts/qemu-zero2w-usb-el0.py

# Zero 2 W EL0 DWC2 host channels + BOT READ(10) LBA0 → `usbd: bot sector0 OK`.
test-zero2w-usb-bot:
    python3 scripts/qemu-zero2w-usb-bot.py

# Zero 2 W with the full userspace on raspi3ap: the smokes of QEMU virt on up to four cores.
# TEMPORI_BOARD=zero2w selects the board for each script.
test-zero2w-smp:
    #!/usr/bin/env bash
    set -euo pipefail
    export TEMPORI_BOARD=zero2w
    for args in "" --single --isolated; do python3 scripts/bsh-smoke.py $args; done
    python3 scripts/smp-pair.py
    python3 scripts/smp-contract.py
    python3 scripts/dynamic-smoke.py
    python3 scripts/bpoll-bench.py
    python3 scripts/mm-smoke.py
    python3 scripts/ram-smoke.py
    python3 scripts/aspace-smoke.py
    python3 scripts/process-smoke.py
    python3 scripts/caps-smoke.py
    python3 scripts/bird-smoke.py
    python3 scripts/bare-smoke.py
    python3 scripts/bare-lifecycle.py
    python3 scripts/bare-link-smoke.py

# Zero 2 W I2C1 on raspi3ap: lease, GPU IRQ 53 through bpoll, i2cd on cores 1 to 3.
test-zero2w-i2c:
    python3 scripts/zero2w-i2c-smoke.py

test-net:
    cargo test --locked -p kernel --lib
    cargo test --locked -p tempori --lib
    python3 scripts/net-smoke.py 4

test-unified:
    python3 scripts/unified-smoke.py
