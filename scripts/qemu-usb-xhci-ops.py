#!/usr/bin/env python3
"""Guest probe: ``USB_XHCI=1 ./run-bird smp=2 user=usb`` → xHCI caps + run banners.

Expects serial lines from usbd after usbinit grants Device::Usb0:
  - ``usbd: xhci caps``
  - ``usbd: xhci run``

Does **not** claim BOT READ(10) / TEMPORI-USB-SECTOR0; `qemu-usb-bot.py` and `qemu-usb-vfs.py` do.

Env:
  QEMU_AARCH64, QEMU_USB_XHCI_TIMEOUT (seconds, default 45),
  STRICT_QEMU=1 — fail if QEMU missing instead of skip.
"""

from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

from qemu_common import find_qemu, repo_root, stop_session, stream_until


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

    cmd = [str(root / "run-bird"), "smp=2", "user=usb"]
    print("qemu-usb-xhci-ops:", " ".join(cmd), "USB_XHCI=1", flush=True)

    proc = subprocess.Popen(
        cmd,
        cwd=root,
        env=env,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        start_new_session=True,
    )
    assert proc.stdout is not None

    needles = (b"usbd: xhci caps", b"usbd: xhci run")
    try:
        found, captured = stream_until(proc, list(needles), timeout)
    finally:
        stop_session(proc, quit_serial=True)

    missing = [n.decode() for n, ok in found.items() if not ok]
    if missing:
        tail = captured[-4000:].decode("utf-8", errors="replace")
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
