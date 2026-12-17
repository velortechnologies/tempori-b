#!/usr/bin/env python3
"""Prepare and probe QEMU ``virt`` + ``qemu-xhci`` + ``usb-storage`` (Profile B).

This is the Pi 4 / VL805 path stand-in on today's Tempori GICv3 ``virt`` machine.
Unlike ``qemu-zero2w-usb.py`` (raspi3ap + DWC2), this topology matches ``./run``.

Subcommands:
  prepare  — write ``target/usb-smoke.img`` with known sector markers
  probe    — start QEMU paused, assert usb-storage is on ``xhci.0``, exit
  run      — interactive QEMU monitor on stdio (paused; topology only)
  print    — print the argv that ``run`` / ``probe`` would use

Env:
  QEMU_AARCH64 — qemu-system-aarch64 path
  USB_HUB=1    — insert ``usb-hub`` between xHCI and ``usb-storage``
  USB_IMAGE    — override raw image path (default ``target/usb-smoke.img``)
  USB_RW=1     — attach the stick read-write (default readonly)

Guest boot with the same devices: ``USB_XHCI=1 ./run`` or
``USB_XHCI=1 python3 scripts/qemu-boot.py`` (see ``docs/usb.md``).
"""

from __future__ import annotations

import os
import subprocess
import sys
import time
from pathlib import Path

from qemu_common import find_qemu, qemu_machine_usb_xhci, repo_root
from qemu_usb import (
    ensure_smoke_image,
    smoke_image_path,
    virt_xhci_usb_device_args,
)


def _image() -> Path:
    env = os.environ.get("USB_IMAGE")
    return Path(env) if env else smoke_image_path()


def _hub() -> bool:
    return os.environ.get("USB_HUB", "") in ("1", "true", "yes")


def _readonly() -> bool:
    return os.environ.get("USB_RW", "") not in ("1", "true", "yes")


def build_cmd(*, paused: bool) -> list[str]:
    qemu = find_qemu()
    if qemu is None:
        raise SystemExit(
            "qemu-virt-xhci-usb: QEMU missing; set QEMU_AARCH64 or install qemu-system-aarch64"
        )
    image = ensure_smoke_image(_image())
    cmd = [
        qemu,
        "-M",
        qemu_machine_usb_xhci(),
        "-cpu",
        "cortex-a72",
        "-m",
        "256",
        "-nographic",
        "-serial",
        "null",
        "-monitor",
        "stdio",
        *virt_xhci_usb_device_args(image, hub=_hub(), readonly=_readonly()),
    ]
    if paused:
        cmd.append("-S")
    return cmd


def cmd_prepare() -> int:
    path = ensure_smoke_image(_image())
    print(f"usb image: {path} ({path.stat().st_size} bytes)")
    return 0


def cmd_print() -> int:
    print(" ".join(build_cmd(paused=True)))
    return 0


def cmd_probe() -> int:
    cmd = build_cmd(paused=True)
    proc = subprocess.Popen(
        cmd,
        cwd=repo_root(),
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    assert proc.stdin is not None and proc.stdout is not None
    try:
        # Give QEMU a moment to open the monitor before sending HMP.
        time.sleep(0.4)
        out, _ = proc.communicate("info usb\nquit\n", timeout=8)
    except subprocess.TimeoutExpired:
        proc.kill()
        out = proc.communicate()[0] or ""
        raise SystemExit("qemu-virt-xhci-usb probe: timed out\n" + out[-2000:])

    ok_msd = "QEMU USB MSD" in out or "usbmsd0" in out
    ok_hub = (not _hub()) or ("QEMU USB Hub" in out or "usbhub0" in out)
    if proc.returncode not in (0, None) and not ok_msd:
        raise SystemExit(
            f"qemu-virt-xhci-usb probe: qemu exit {proc.returncode}\n{out[-2000:]}"
        )
    if not ok_msd or not ok_hub:
        raise SystemExit(
            "qemu-virt-xhci-usb probe: expected USB MSD"
            + (" + Hub" if _hub() else "")
            + " on virt qemu-xhci\n"
            + out[-2000:]
        )
    print(
        "virt qemu-xhci:"
        + (" hub+" if _hub() else " ")
        + "usb-storage OK"
        + f" image={_image()}"
    )
    return 0


def cmd_run() -> int:
    cmd = build_cmd(paused=True)
    print(
        "Tempori-B | QEMU virt + qemu-xhci | monitor on stdio | quit to exit",
        flush=True,
    )
    print(
        "note: topology only; guest boot with USB: USB_XHCI=1 ./run",
        flush=True,
    )
    return subprocess.run(cmd, cwd=repo_root()).returncode


def main() -> int:
    args = sys.argv[1:]
    action = args[0] if args else "probe"
    if action in ("-h", "--help", "help"):
        print(__doc__)
        return 0
    if action == "prepare":
        return cmd_prepare()
    if action == "print":
        return cmd_print()
    if action == "probe":
        return cmd_probe()
    if action == "run":
        return cmd_run()
    raise SystemExit(f"unknown action {action!r}; use prepare|probe|run|print")


if __name__ == "__main__":
    raise SystemExit(main())
