#!/usr/bin/env python3
"""Boot `kernel` under QEMU `virt`, capture serial: multiple `-append` modes per forge consensus.

- **regular** (no `-append`): figlet banner + ustar ramdisk probe (`/sbin/init` marker). Bare ELF on
  `virt` does not get `linux,initrd-*` from QEMU's ``-initrd`` alone — smoke uses ``dumpdtb`` + ``fdtput``
  + ``-device loader`` at fixed PA ``0x42f00000`` (see ``INITRD_PHYS_LOAD``). ``-m 64`` keeps the blob
  inside the identity-mapped RAM carve-out.
- **test-scheduler**: boot + A/B threads + monotonic `T=<ms>ms` (strictly increasing ms).
- **test-timer**: multiple `.` from non-IRQ idle path.
- **test-ipc**: kernel-brokered IPC demo (infinite A↔B ping-pong; timestamped route lines).
- **test-mmu-fault**: deliberate unmapped read after MMU enable; expect Data Abort + DFSC on serial.
- **test-mmu-b**: stage-1B `TTBR0` + user-window copy, handled user abort, and two scheduler uqword lines.

Without `qemu-system-aarch64` on PATH (or `QEMU_AARCH64`), exits 0 with a warning so host-only
workflows still pass; set `STRICT_QEMU=1` to fail hard if QEMU is missing.

By default this script builds the **release** kernel (same class of bugs as `just boot` / production).
Set `QEMU_SMOKE_DEBUG_KERNEL=1` to use the debug ELF for faster local iteration.
"""

from __future__ import annotations

import os
import re
import subprocess
import sys
import tempfile
import time
from collections.abc import Callable
from pathlib import Path

from qemu_common import find_qemu, kernel_elf, qemu_machine, repo_root

_SCRIPTS = Path(__file__).resolve().parent
if str(_SCRIPTS) not in sys.path:
    sys.path.insert(0, str(_SCRIPTS))
from qemu_virt_initrd import INITRD_PHYS_LOAD, merge_virt_dtb_initrd_chosen
from usermode1_common import write_initrd_tar


def scenario_timeout(default: float, scenario_name: str) -> float:
    """Hard-realtime harnesses need more wall-clock under TCG than the default smoke budget."""
    if "hard-realtime" in scenario_name:
        return max(default, 90.0)
    if scenario_name == "test-irq-latency":
        return max(default, 45.0)
    return default


def run_capture(
    qemu: str,
    kernel: Path,
    machine: str,
    timeout: float,
    append: str | None,
    *,
    cpus: int = 1,
    mem_mb: int = 64,
    merged_dtb: Path | None = None,
    initrd_loader: Path | None = None,
    initrd_load_addr: int | None = None,
) -> str:
    with tempfile.NamedTemporaryFile(prefix="rtos-serial-", delete=False) as f:
        serial_path = f.name

    cmd = [
        qemu,
        "-M",
        machine,
        "-smp",
        str(cpus),
        "-m",
        str(mem_mb),
        "-cpu",
        "cortex-a72",
        "-display",
        "none",
        "-monitor",
        "none",
        "-serial",
        f"file:{serial_path}",
        "-kernel",
        str(kernel),
    ]
    if merged_dtb is not None:
        cmd.extend(["-dtb", str(merged_dtb)])
    if initrd_loader is not None and initrd_load_addr is not None:
        cmd.extend(
            [
                "-device",
                f"loader,file={initrd_loader},addr={initrd_load_addr},force-raw=on",
            ]
        )
    if append is not None:
        cmd.extend(["-append", append])

    try:
        subprocess.run(cmd, check=False, timeout=timeout, stdin=subprocess.DEVNULL)
    except subprocess.TimeoutExpired:
        pass

    data = Path(serial_path).read_bytes()
    Path(serial_path).unlink(missing_ok=True)
    return data.decode("utf-8", errors="replace")


def _ab_line_count(text: str, letter: str) -> int:
    """Scheduler demo prints `A`/`B` as their own line; UART uses CRLF on LF."""
    return len(re.findall(rf"^{letter}\r?\n", text, flags=re.MULTILINE))


def check_common(text: str) -> str | None:
    if "temporis stage0: boot OK" not in text:
        return "missing boot banner"
    if not re.search(r"CurrentEL=1\b", text):
        return "missing EL1 CurrentEL line"
    if "] 0: ready" not in text:
        return "missing kernel ready line (] 0: ready from task_puts)"
    return None


# First line of `figlet -f speed Nucleus paratus` (matches `kernel/res/nucleus_banner.txt`).
REGULAR_BANNER_MARK = "_____   __            ______"
USERMODE1_MARKER = "[usermode-1] /sbin/init: located, valid ELF"


def check_regular(text: str) -> str | None:
    if err := check_common(text):
        return err
    if REGULAR_BANNER_MARK not in text:
        return "regular mode: missing ASCII banner (first figlet line)"
    for line in ("ramfs: /: bin/ dev/ etc/ sbin/", "ramfs: /sbin: init"):
        if line not in text.splitlines():
            return f"regular mode: missing directory listing: {line}"
    if USERMODE1_MARKER not in text:
        return "regular mode: missing usermode-1 initrd success marker"
    if "usermode-1: panic" in text:
        return "regular mode: unexpected usermode-1 panic line"
    if _ab_line_count(text, "A") != 0 or _ab_line_count(text, "B") != 0:
        return "regular mode: unexpected A/B scheduler lines"
    return None


def check_test_scheduler(text: str) -> str | None:
    if err := check_common(text):
        return err
    if REGULAR_BANNER_MARK in text:
        return "test-scheduler: unexpected regular-mode ASCII banner (wrong mode?)"
    if _ab_line_count(text, "A") < 2 or _ab_line_count(text, "B") < 2:
        return "test-scheduler: expected multiple A/B lines"
    t_ms = [int(m.group(1)) for m in re.finditer(r"T=(\d+)ms", text)]
    if len(t_ms) < 2:
        return "test-scheduler: expected at least two T=<ms>ms lines"
    for a, b in zip(t_ms, t_ms[1:]):
        if b <= a:
            return "test-scheduler: T= ms must be strictly increasing"
    wall_ms = int(float(os.environ.get("QEMU_SMOKE_TIMEOUT", "12")) * 1000.0)
    if t_ms[-1] > wall_ms * 1_000_000:
        return "test-scheduler: final T= absurd vs timeout"
    return None


def check_test_timer(text: str) -> str | None:
    if err := check_common(text):
        return err
    dots = text.count(".")
    if dots < 4:
        return "test-timer: expected multiple '.' from idle"
    if REGULAR_BANNER_MARK in text:
        return "test-timer: unexpected regular-mode ASCII banner"
    return None


def _ipc_route_line_count(text: str) -> int:
    # Timestamped: `[secs.micros] TASK: sender -> receiver: seq`
    return len(
        re.findall(
            r"^\[[^\]]+\] \d+: \d+ -> \d+: \d+\r?\n",
            text,
            flags=re.MULTILINE,
        )
    )


def check_test_ipc(text: str) -> str | None:
    if err := check_common(text):
        return err
    if REGULAR_BANNER_MARK in text:
        return "test-ipc: unexpected regular-mode ASCII banner"
    if "ipc: A start" not in text or "ipc: B start" not in text:
        return "test-ipc: missing ipc thread banners"
    n = _ipc_route_line_count(text)
    if n < 3:
        return f"test-ipc: expected at least three 'sender -> receiver: n' lines, got {n}"
    return None


def check_test_hard_realtime_smoke(text: str) -> str | None:
    if err := check_common(text):
        return err
    if REGULAR_BANNER_MARK in text:
        return "test-hard-realtime-smoke: unexpected regular-mode ASCII banner"
    if "rt: sleeper suites complete" not in text:
        return "test-hard-realtime-smoke: missing completion banner"
    if text.count("rt: summary phase=") < 2:
        return "test-hard-realtime-smoke: expected idle + yield-storm summaries"
    if "real_timer_irq_fiq_count=" not in text:
        return "test-hard-realtime-smoke: missing real_timer_irq_fiq_count line"
    if "VERDICT: SMOKE_OK" not in text:
        return "test-hard-realtime-smoke: missing QEMU smoke verdict"
    return None


def check_test_hard_realtime_ipc(text: str) -> str | None:
    if err := check_common(text):
        return err
    if REGULAR_BANNER_MARK in text:
        return "test-hard-realtime-ipc: unexpected regular-mode ASCII banner"
    if "rt: summary phase=ipc-handoff" not in text:
        return "test-hard-realtime-ipc: missing ipc-handoff summary"
    if "real_timer_irq_fiq_count=" not in text:
        return "test-hard-realtime-ipc: missing real_timer_irq_fiq_count line"
    if "VERDICT: SMOKE_OK" not in text:
        return "test-hard-realtime-ipc: missing QEMU smoke verdict"
    if "rt: ipc receiver finished" not in text:
        return "test-hard-realtime-ipc: missing receiver completion line"
    return None


def check_test_irq_latency(text: str) -> str | None:
    if err := check_common(text):
        return err
    if REGULAR_BANNER_MARK in text:
        return "test-irq-latency: unexpected regular-mode ASCII banner"
    if "irq-latency: VERDICT=COMPLETE" not in text:
        return "test-irq-latency: missing VERDICT=COMPLETE"
    if "irq-latency: samples=" not in text:
        return "test-irq-latency: missing samples line"
    if "irq-latency: delivery_ticks" not in text:
        return "test-irq-latency: missing delivery_ticks summary"
    if "irq-latency: wake_to_thread_ticks" not in text:
        return "test-irq-latency: missing wake_to_thread_ticks summary"
    return None


def check_test_mmu_fault(text: str) -> str | None:
    if "temporis stage0: boot OK" not in text:
        return "test-mmu-fault: missing boot banner"
    if not re.search(r"CurrentEL=1\b", text):
        return "test-mmu-fault: missing EL1 CurrentEL line"
    if "] 0: ready" in text:
        return "test-mmu-fault: scheduler should not start in this mode"
    if "mmu-a: deliberate unmapped VA read" not in text:
        return "test-mmu-fault: missing deliberate-fault banner"
    if "Data Abort" not in text:
        return "test-mmu-fault: missing Data Abort classification"
    if "dfsc=" not in text:
        return "test-mmu-fault: missing DFSC field"
    if "Translation fault" not in text:
        return "test-mmu-fault: expected translation fault DFSC decode"
    return None


def check_test_mmu_b(text: str) -> str | None:
    if err := check_common(text):
        return err
    if "temporis stage1: mmu-b" not in text:
        return "test-mmu-b: missing stage-1B banner"
    if "mmu-b: smoke copy+user-window fault ok" not in text:
        return "test-mmu-b: missing smoke-ok line"
    if "user-range data abort handled" not in text:
        return "test-mmu-b: missing handled user abort line"
    if "t1 uqword=10001" not in text or "t2 uqword=20002" not in text:
        return "test-mmu-b: expected t1=10001 and t2=20002 uqword lines"
    return None


def main() -> int:
    root = repo_root()
    use_release = os.environ.get("QEMU_SMOKE_DEBUG_KERNEL", "").strip() != "1"
    kernel = kernel_elf(root, release=use_release)
    qemu = find_qemu()
    if qemu is None:
        msg = "qemu-smoke: QEMU missing; set QEMU_AARCH64 or install qemu-system-aarch64"
        if os.environ.get("STRICT_QEMU") == "1":
            print(msg, file=sys.stderr)
            return 1
        print(f"{msg} (STRICT_QEMU=1 to fail)")
        return 0

    cargo_cmd = [
        "cargo",
        "build",
        "-p",
        "kernel",
        "--target",
        "aarch64-unknown-none-softfloat",
    ]
    if use_release:
        cargo_cmd.append("--release")
    print(f"qemu-smoke: {' '.join(cargo_cmd)}", flush=True)
    subprocess.run(cargo_cmd, cwd=root, check=True)
    if not kernel.is_file():
        print(f"qemu-smoke: kernel binary missing: {kernel}", file=sys.stderr)
        return 1

    default_timeout = float(os.environ.get("QEMU_SMOKE_TIMEOUT", "12"))
    total_budget = float(os.environ.get("QEMU_SMOKE_TOTAL_TIMEOUT", "900"))
    started = time.monotonic()
    machine = qemu_machine()

    scenarios: list[tuple[str, str | None, Callable[[str], str | None], bool]] = [
        ("regular", None, check_regular, True),
        ("test-scheduler", "mode=test-scheduler", check_test_scheduler, False),
        ("test-timer", "mode=test-timer", check_test_timer, False),
        ("test-ipc", "mode=test-ipc", check_test_ipc, False),
        ("test-hard-realtime-smoke", "mode=test-hard-realtime-smoke", check_test_hard_realtime_smoke, False),
        ("test-hard-realtime-ipc", "mode=test-hard-realtime-ipc", check_test_hard_realtime_ipc, False),
        ("test-mmu-fault", "mode=test-mmu-fault", check_test_mmu_fault, False),
        ("test-irq-latency", "mode=test-irq-latency", check_test_irq_latency, False),
        ("test-mmu-b", "mode=test-mmu-b", check_test_mmu_b, False),
    ]

    try:
        with tempfile.NamedTemporaryFile(
            prefix="rtos-initrd-", suffix=".tar", delete=False
        ) as f:
            write_initrd_tar(f.name)
            initrd_regular = Path(f.name)
    except OSError as e:
        print(f"qemu-smoke: could not write initrd: {e}", file=sys.stderr)
        return 1

    base_dtb_path: Path | None = None
    merged_dtb_path: Path | None = None
    try:
        with tempfile.NamedTemporaryFile(
            prefix="rtos-virt-base-", suffix=".dtb", delete=False
        ) as b:
            base_dtb_path = Path(b.name)
        with tempfile.NamedTemporaryFile(
            prefix="rtos-virt-merged-", suffix=".dtb", delete=False
        ) as m:
            merged_dtb_path = Path(m.name)
        merge_virt_dtb_initrd_chosen(
            qemu,
            machine,
            base_dtb_path,
            merged_dtb_path,
            initrd_regular,
            load_addr=INITRD_PHYS_LOAD,
        )
    except (FileNotFoundError, subprocess.CalledProcessError, OSError) as e:
        print(f"qemu-smoke: merge DTB + initrd failed: {e}", file=sys.stderr)
        for p in (initrd_regular, base_dtb_path, merged_dtb_path):
            if p is not None:
                p.unlink(missing_ok=True)
        return 1

    def cleanup_dtb_artifacts() -> None:
        for p in (initrd_regular, base_dtb_path, merged_dtb_path):
            if p is not None:
                p.unlink(missing_ok=True)

    with_bench = False
    for name, append, check, use_initrd in scenarios:
        if time.monotonic() - started > total_budget:
            print(f"qemu-smoke: total budget exceeded at [{name}]", file=sys.stderr)
            cleanup_dtb_artifacts()
            return 1
        print(f"qemu-smoke: [{name}] start", flush=True)
        scenario_started = time.monotonic()
        needs_bench = name.startswith("test-hard-realtime")
        if needs_bench != with_bench:
            flags = ["--features", "rt-bench"] if needs_bench else []
            print(f"qemu-smoke: {' '.join(cargo_cmd + flags)}", flush=True)
            subprocess.run(cargo_cmd + flags, cwd=root, check=True)
            with_bench = needs_bench
        timeout = scenario_timeout(default_timeout, name)
        text = run_capture(
            qemu,
            kernel,
            machine,
            timeout,
            append,
            merged_dtb=merged_dtb_path if use_initrd else None,
            initrd_loader=initrd_regular if use_initrd else None,
            initrd_load_addr=INITRD_PHYS_LOAD if use_initrd else None,
        )
        print(
            f"qemu-smoke: [{name}] done in {time.monotonic() - scenario_started:.1f}s",
            flush=True,
        )
        err = check(text)
        if err is not None:
            print(f"qemu-smoke [{name}]: {err}", file=sys.stderr)
            print(text[-4000:], file=sys.stderr)
            cleanup_dtb_artifacts()
            return 1

    cleanup_dtb_artifacts()
    print(
        "qemu-smoke: ok (regular+initrd + test-scheduler + test-timer + test-ipc + "
        "test-hard-realtime-smoke + test-hard-realtime-ipc + test-mmu-fault + test-irq-latency + test-mmu-b)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
