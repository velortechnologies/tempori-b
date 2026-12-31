#!/usr/bin/env python3
"""Guest probe: ``USB_XHCI=1 ./run-bird smp=2 user=usb`` → BOT READ(10) LBA0.

Expects serial lines from usbd after xHCI enum + MSC BOT:
  - ``usbd: xhci ports usb3=1..4 usb2=5..8`` (Supported Protocol capabilities of qemu-xhci)
  - ``usbd: msd if=0 in=0x81 out=0x02`` (endpoints parsed from the descriptors)
  - ``usbd: registered sda`` and ``usbinit: registered /bird/dev/sda blocks=16384``
  - ``blkread: /bird/dev/sda lba0 OK`` (the peer process compares the sector-0 bytes itself)
  - ``usbinit: peer read OK`` and ``usbinit: registry online``

With ``USB_HUB=1``, QEMU inserts ``usb-hub`` and usbd walks every hub port
before BOT (same success banners).

Also accepts intermediate banners for diagnostics on failure:
  - ``usbd: xhci caps``, ``usbd: xhci run``, ``usbd: xhci port PED``, …
  - ``usbd: xhci hub path`` when storage is behind a hub

Env:
  QEMU_AARCH64, QEMU_USB_BOT_TIMEOUT (seconds, default 60),
  USB_HUB=1 — storage behind ``usb-hub`` on qemu-xhci (``USB_HUB_PORT=1..8`` picks the hub port),
  STRICT_QEMU=1 — fail if QEMU missing instead of skip.
"""

from __future__ import annotations

import os
import subprocess
import sys

from qemu_common import find_qemu, repo_root, require_irq_wakes, stop_session, stream_until


def _strict_qemu() -> bool:
    return os.environ.get("STRICT_QEMU", "") in ("1", "true", "yes")


def main() -> int:
    root = repo_root()
    if find_qemu() is None:
        msg = (
            "qemu-usb-bot: QEMU missing; set QEMU_AARCH64 or install "
            "qemu-system-aarch64"
        )
        if _strict_qemu():
            raise SystemExit(msg)
        print(msg + " (skip)", file=sys.stderr)
        return 0

    timeout = float(os.environ.get("QEMU_USB_BOT_TIMEOUT", "60"))
    env = os.environ.copy()
    env["USB_XHCI"] = "1"
    env.setdefault("RTOS_KERNEL_RELEASE", "1")
    hub = os.environ.get("USB_HUB", "") in ("1", "true", "yes")
    if hub:
        env["USB_HUB"] = "1"

    cmd = [str(root / "run-bird"), "smp=2", "user=usb"]
    hub_note = " USB_HUB=1" if hub else ""
    print("qemu-usb-bot:", " ".join(cmd), "USB_XHCI=1" + hub_note, flush=True)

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

    needles = (
        b"usb: window mapped pages=4",
        b"usbd: regs mapped",
        b"usbd: xhci ports usb3=1..4 usb2=5..8",
        b"usbd: msd if=0 in=0x81 out=0x02",
        b"usbd: msc ready blocks=16384 block=512",
        b"usbd: registered sda",
        b"usbd: ready",
        b"usbinit: registered /bird/dev/sda blocks=16384",
        b"blkread: /bird/dev/sda lba0 OK",
        b"usbinit: peer read OK",
        b"usbinit: registry online",
    )
    try:
        found, captured = stream_until(proc, list(needles), timeout)
    finally:
        stop_session(proc, quit_serial=True)

    missing = [n.decode() for n, ok in found.items() if not ok]
    if missing:
        tail = captured[-6000:].decode("utf-8", errors="replace")
        raise SystemExit(
            "qemu-usb-bot: missing "
            + ", ".join(missing)
            + " within "
            + str(timeout)
            + "s\n--- serial tail ---\n"
            + tail
        )
    require_irq_wakes("qemu-usb-bot", captured)
    print("qemu-usb-bot: PASS", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
