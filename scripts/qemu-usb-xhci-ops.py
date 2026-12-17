#!/usr/bin/env python3
"""Guest probe: ``USB_XHCI=1 ./run smp=2 user=usb`` → xHCI caps + run banners.

Expects serial lines from usbd after usbinit grants Device::Usb0:
  - ``usbd: xhci caps``
  - ``usbd: xhci run``

Does **not** claim BOT READ(10) / TEMPORI-USB-SECTOR0 — that remains TODO.

Env:
  QEMU_AARCH64, QEMU_USB_XHCI_TIMEOUT (seconds, default 45),
  STRICT_QEMU=1 — fail if QEMU missing instead of skip.
"""

from __future__ import annotations

import os
import subprocess
import sys
import time
from pathlib import Path

from qemu_common import find_qemu, repo_root


def _strict_qemu() -> bool:
    return os.environ.get("STRICT_QEMU", "") in ("1", "true", "yes")


def main() -> int:
    root = repo_root()
    if find_qemu() is None:
        msg = (
            "qemu-usb-xhci-ops: QEMU missing; set QEMU_AARCH64 or install "
            "qemu-system-aarch64"
        )
        if _strict_qemu():
            raise SystemExit(msg)
        print(msg + " (skip)", file=sys.stderr)
        return 0

    timeout = float(os.environ.get("QEMU_USB_XHCI_TIMEOUT", "45"))
    env = os.environ.copy()
    env["USB_XHCI"] = "1"
    env.setdefault("RTOS_KERNEL_RELEASE", "1")

    cmd = [str(root / "run"), "smp=2", "user=usb"]
    print("qemu-usb-xhci-ops:", " ".join(cmd), "USB_XHCI=1", flush=True)

    proc = subprocess.Popen(
        cmd,
        cwd=root,
        env=env,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        bufsize=1,
    )
    assert proc.stdout is not None
    assert proc.stdin is not None

    needles = (b"usbd: xhci caps", b"usbd: xhci run")
    found = {n: False for n in needles}
    buf = bytearray()
    end = time.monotonic() + timeout
    try:
        while time.monotonic() < end and not all(found.values()):
            line = proc.stdout.readline()
            if line == "" and proc.poll() is not None:
                break
            if line:
                sys.stdout.write(line)
                sys.stdout.flush()
                raw = line.encode("utf-8", errors="replace")
                buf.extend(raw)
                for n in needles:
                    if n in raw:
                        found[n] = True
            else:
                time.sleep(0.05)
    finally:
        try:
            proc.stdin.write("\x01x")
            proc.stdin.flush()
        except OSError:
            pass
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=3)

    missing = [n.decode() for n, ok in found.items() if not ok]
    if missing:
        tail = bytes(buf[-4000:]).decode("utf-8", errors="replace")
        raise SystemExit(
            "qemu-usb-xhci-ops: missing "
            + ", ".join(missing)
            + " within "
            + str(timeout)
            + "s\n--- serial tail ---\n"
            + tail
        )
    print("qemu-usb-xhci-ops: PASS (caps + run)", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
