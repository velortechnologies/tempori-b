#!/usr/bin/env python3
"""Serial capture smoke for **real** Raspberry Pi 5 (meeting gate: banner on wire).

Does **not** flash the SD card. The USB UART is on the **management host** in the forge lab
(``ssh root@10.90.1.120``, ``/dev/ttyUSB0``). Run from your dev machine with **``PI5_HOST``** so the
script reads serial **over SSH**; or run the script **on** that host with ``PI5_HOST`` unset (local
``termios`` path).

For **build + flash + serial**, use ``scripts/pi5-full-rite.py`` (destructive on ``/dev/sda1``).

**Pass criteria** (same core lines as QEMU smoke, plus board tag):

- ``temporis stage0: boot OK``
- ``CurrentEL=1``
- ``Board: rpi5`` (kernel must be built with ``RTOS_BOARD=rpi5``)

Env:

- ``PI5_HOST`` — if set (e.g. ``root@10.90.1.120``), capture runs on that host via ``ssh`` (recommended from laptops).
- ``PI5_SERIAL`` — device path **on the machine that opens it** (default ``/dev/ttyUSB0``): remote path when using ``PI5_HOST``, local path otherwise.
- ``PI5_SMOKE_TIMEOUT`` — wall-clock seconds to read (default ``20``).
- ``PI5_SSH_OPTS`` — extra ``ssh`` CLI args (space-separated string, optional).
- ``STRICT_PI5`` — if ``1`` and **local** mode: fail when the serial device is missing. Remote mode (``PI5_HOST`` set) always fails hard on SSH or banner errors.
- ``PI5_NO_BUILD`` — if ``1``, skip ``cargo build`` (image flashed separately).
- ``PI5_DEVBOARD_RESET`` — if ``1`` and ``PI5_HOST`` is set: ``devboard off/on`` on the lab host
  before capture (Regular boot prints the banner once; a second ``cat`` after boot sees silence).
- ``PI5_PROBE_BUILD`` — if ``1``, ``cargo build`` uses ``--features pi5-probe`` (UART spam only).
- ``PI5_EXPECT_PROBE`` — if ``1``, pass criteria use the probe line instead of the full stage0 banner.
- ``PI5_EXPECT_C_PROBE`` — if ``1``, pass criteria look for ``it works`` (archived ``experiments/pi-c-probe/probe.img`` on wire).
- ``PI5_EXPECT_TEST_HARD_REALTIME_SMOKE`` / ``PI5_EXPECT_TEST_HARD_REALTIME_IPC`` — if ``1``, require
  the corresponding ``mode=`` harness output on serial (raise ``PI5_SMOKE_TIMEOUT`` if needed; flash
  with ``PI5_CMDLINE_MODE=…`` via ``pi5-full-rite``).
- ``PI5_EXPECT_TEST_IRQ_LATENCY`` — if ``1``, require ``irq-latency: VERDICT=COMPLETE`` (flash with
  ``PI5_CMDLINE_MODE=test-irq-latency``).
- ``PI5_EXPECT_USERMODE1`` — if ``1``, require usermode-1 initrd marker (DT ``linux,initrd-*`` + tar ``/sbin/init``; see ``rtos/meetings/usermode-1``).
- ``PI5_REQUIRE_EARLY_WIRE`` — if ``1``, require legacy asm ``012!34`` after relocate (off by default; kernel no longer prints it).
- ``PI5_SKIP_EARLY_WIRE`` — if ``1``, never require early-wire (default); kept for older scripts.
- ``PI5_DUAL_BAUD`` — if ``1``, capture at **115200 and 9600** (Ferrum UART-clock gate). Default **on**
  when probe is expected (``PI5_EXPECT_PROBE`` / ``PI5_PROBE_BUILD``); set ``PI5_DUAL_BAUD=0`` to force single baud.
"""

from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

from qemu_common import repo_root

from pi5_common import (
    capture_pi5_serial,
    check_pi5_banner,
    check_pi5_c_probe,
    check_pi5_early_wire,
    check_pi5_probe,
    check_pi5_test_hard_realtime_ipc,
    check_pi5_test_hard_realtime_smoke,
    check_pi5_test_irq_latency,
    check_pi5_usermode1,
    dual_baud_wanted,
    maybe_build_rpi5,
    parse_ssh_opts,
    pi5_rt_diagnostic_excerpt,
)


def main() -> int:
    root = repo_root()
    serial_path = os.environ.get("PI5_SERIAL", "/dev/ttyUSB0")
    strict = os.environ.get("STRICT_PI5") == "1"
    timeout = float(os.environ.get("PI5_SMOKE_TIMEOUT", "20"))
    expect_rt_smoke = os.environ.get("PI5_EXPECT_TEST_HARD_REALTIME_SMOKE") == "1"
    expect_rt_ipc = os.environ.get("PI5_EXPECT_TEST_HARD_REALTIME_IPC") == "1"
    expect_irq_latency = os.environ.get("PI5_EXPECT_TEST_IRQ_LATENCY") == "1"
    expect_um1 = os.environ.get("PI5_EXPECT_USERMODE1") == "1"
    if expect_rt_smoke or expect_rt_ipc or expect_irq_latency:
        timeout = max(timeout, 120.0)
    host = os.environ.get("PI5_HOST", "").strip()
    ssh_extra = parse_ssh_opts(os.environ.get("PI5_SSH_OPTS", ""))

    remote = bool(host)

    if not remote:
        dev = Path(serial_path)
        if not dev.exists():
            msg = f"pi5-smoke: serial device missing: {serial_path}"
            if strict:
                print(msg, file=sys.stderr)
                return 1
            print(
                f"{msg} (set PI5_HOST=root@10.90.1.120 for lab management host, "
                "or STRICT_PI5=1 to fail locally)",
                file=sys.stderr,
            )
            return 0

    expect_c = os.environ.get("PI5_EXPECT_C_PROBE") == "1"
    if not expect_c:
        maybe_build_rpi5(root)

    expect_probe = os.environ.get("PI5_EXPECT_PROBE") == "1"
    probe_spam = expect_probe or os.environ.get("PI5_PROBE_BUILD") == "1" or expect_c
    require_early_wire = (
        os.environ.get("PI5_REQUIRE_EARLY_WIRE", "").strip() == "1"
        and os.environ.get("PI5_SKIP_EARLY_WIRE", "").strip() != "1"
        and not expect_c
        and not expect_probe
        and not expect_rt_smoke
        and not expect_rt_ipc
        and not expect_irq_latency
        and not expect_um1
    )
    dual = dual_baud_wanted()
    devboard_reset = os.environ.get("PI5_DEVBOARD_RESET") == "1"

    try:
        text = capture_pi5_serial(
            host if remote else None,
            serial_path,
            timeout,
            ssh_extra,
            remote=remote,
            devboard_reset=devboard_reset,
            dual_baud=dual,
            probe_repeated_tx=probe_spam,
        )
    except OSError as e:
        print(f"pi5-smoke: {e}", file=sys.stderr)
        return 1
    except subprocess.TimeoutExpired:
        print("pi5-smoke: ssh timed out", file=sys.stderr)
        return 1

    if expect_c:
        err = check_pi5_c_probe(text)
    elif expect_probe:
        err = check_pi5_probe(text)
    elif expect_rt_smoke:
        err = check_pi5_test_hard_realtime_smoke(text)
    elif expect_rt_ipc:
        err = check_pi5_test_hard_realtime_ipc(text)
    elif expect_irq_latency:
        err = check_pi5_test_irq_latency(text)
    elif expect_um1:
        err = check_pi5_usermode1(text)
    else:
        err = check_pi5_banner(text)
        if err is None and require_early_wire:
            err = check_pi5_early_wire(text)
    if err is not None:
        print(f"pi5-smoke: {err}", file=sys.stderr)
        if expect_rt_smoke or expect_rt_ipc or expect_irq_latency:
            print(pi5_rt_diagnostic_excerpt(text), file=sys.stderr)
        else:
            print(text[-4000:], file=sys.stderr)
        return 1

    mode = f"ssh {host}" if remote else f"local {serial_path}"
    if expect_c:
        tail = "C probe it works"
    elif expect_probe:
        tail = "probe line"
    elif expect_rt_smoke:
        tail = "test-hard-realtime-smoke harness"
    elif expect_rt_ipc:
        tail = "test-hard-realtime-ipc harness"
    elif expect_irq_latency:
        tail = "test-irq-latency harness (RT-3a)"
    elif expect_um1:
        tail = "usermode-1 initrd marker"
    elif require_early_wire:
        tail = "boot banner + EL1 + Board: rpi5 + legacy early-wire 012!34"
    else:
        tail = "boot banner + EL1 + Board: rpi5"
    print(f"pi5-smoke: ok ({mode}; {tail})")
    meeting = (
        "rtos/meetings/rt-3a-latency"
        if expect_irq_latency
        else "rtos/meetings/pi-2"
    )
    print(
        f"pi5-smoke: if this was real-wire proof, paste capture into Tabularium {meeting}",
        file=sys.stderr,
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
