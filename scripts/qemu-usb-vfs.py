#!/usr/bin/env python3
"""Guest probe: ``/bird/dev/sda`` registered by ``usbd``, read by a peer, listed by vfsd.

Boots ``USB_XHCI=1 ./run-bird smp=2 user=usb`` and checks, in order. With ``TEMPORI_BOARD=zero2w``
it boots the Zero 2 W on all cores, so ``usbd`` runs on another core than the one that takes the IRQ.

  1. The boot log holds the ``blkread:`` lines (the peer compares the bytes itself),
     ``usbinit: peer read OK`` and ``usbinit: registry online``.
  2. ``ls /bird/dev`` lists ``sda``.
  3. ``cat /bird/sys/usb/controllers/0`` prints the controller of the board.
  4. ``ls /bird/sys/usb/devices`` lists a ``usb1-`` device.

The image is read-only. The peer must see ``write protected`` and the image must stay the same.
With ``--write`` the medium is writable: the peer writes and reads back, then this script compares
the whole image after QEMU ends.

With ``--break`` the controller has no ``usb-storage`` (``USB_NO_STORAGE=1``). The probe then
requires ``usbinit: no /bird/dev/sda``, an ``ls /bird/dev`` without ``sda`` and no ``blkread:``
line. The probe exits 0 only when every expectation of the chosen mode holds.

Env: QEMU_AARCH64, QEMU_USB_VFS_TIMEOUT (seconds, default 60), USB_HUB=1, USB_HUB_PORT,
STRICT_QEMU=1.
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
from pathlib import Path

from board import BOARD, run_bird
from qemu_common import PROMPT, Probe, find_qemu, repo_root, stop_session
from qemu_usb import ensure_smoke_image, image_problem


def check_boot(probe: Probe) -> bytes:
    """Waits for the shell and fails if the kernel fell back to the recovery shell."""
    boot = probe.until(PROMPT)
    if b"service startup failed" in probe.data:
        peer = [n for n in bytes(probe.data).splitlines() if n.startswith(b"blkread:")]
        last = peer[-1].decode(errors="replace") if peer else "none"
        probe.fail(f"USB services did not start (recovery shell); last peer line: {last}")
    return boot


def check_storage(probe: Probe, *, writable: bool) -> None:
    boot = check_boot(probe)
    for needle in (
        b"blkread: /bird/dev/sda lba0 OK",
        b"blkread: page read via bpoll OK",
        b"blkread: range OK",
        b"blkread: write OK" if writable else b"blkread: write protected OK",
        b"usbinit: peer read OK",
        b"usbinit: registry online",
    ):
        if needle not in boot and needle not in probe.data:
            probe.fail(f"missing {needle.decode()}")
    listing = probe.run(b"ls /bird/dev")
    if b"sda" not in listing:
        probe.fail("`ls /bird/dev` has no sda")
    controller = probe.run(b"cat /bird/sys/usb/controllers/0")
    if BOARD.usb_controller.encode() not in controller:
        probe.fail(f"`cat /bird/sys/usb/controllers/0` is not {BOARD.usb_controller}")
    devices = probe.run(b"ls /bird/sys/usb/devices")
    if b"usb1-" not in devices:
        probe.fail("`ls /bird/sys/usb/devices` has no usb1- device")


def check_no_storage(probe: Probe) -> None:
    check_boot(probe)
    if b"usbinit: no /bird/dev/sda" not in probe.data:
        probe.fail("missing `usbinit: no /bird/dev/sda`")
    listing = probe.run(b"ls /bird/dev")
    if b"sda" in listing:
        probe.fail("`ls /bird/dev` lists sda without storage")
    if b"blkread:" in probe.data:
        probe.fail("blkread ran without storage")


def main() -> int:
    root = repo_root()
    strict = os.environ.get("STRICT_QEMU", "") in ("1", "true", "yes")
    if find_qemu() is None:
        msg = "qemu-usb-vfs: QEMU missing; set QEMU_AARCH64 or install qemu-system-aarch64"
        if strict:
            raise SystemExit(msg)
        print(msg + " (skip)", file=sys.stderr)
        return 0

    broken = "--break" in sys.argv[1:]
    writable = "--write" in sys.argv[1:]
    mode = "break" if broken else "write" if writable else "read-only"
    timeout = float(os.environ.get("QEMU_USB_VFS_TIMEOUT", "60"))
    with tempfile.TemporaryDirectory(prefix="usb-vfs-") as tmp:
        image = ensure_smoke_image(Path(tmp) / "disk.img")
        env = os.environ.copy()
        env.update(BOARD.usb_env(storage=not broken))
        env["USB_IMAGE"] = str(image)
        env["USB_RW"] = "1" if writable else "0"
        env.setdefault("RTOS_KERNEL_RELEASE", "1")
        cmd = run_bird("smp=4 user=usb")
        print("qemu-usb-vfs:", " ".join(cmd), mode, flush=True)
        proc = subprocess.Popen(
            cmd,
            cwd=root,
            env=env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        probe = Probe("qemu-usb-vfs", proc, timeout)
        try:
            if broken:
                check_no_storage(probe)
            else:
                check_storage(probe, writable=writable)
        finally:
            stop_session(proc, quit_serial=True)
        problem = image_problem(image, written=writable)
        if problem:
            probe.fail(problem)
    print(f"qemu-usb-vfs: PASS ({BOARD.name}, {mode})", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
