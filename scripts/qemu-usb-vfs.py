#!/usr/bin/env python3
"""Guest probe: ``/bird/dev/sda`` registered by ``usbd``, read by a peer, listed by vfsd.

Boots ``USB_XHCI=1 ./run-bird smp=2 user=usb`` and checks, in order:

  1. The boot log holds ``blkread: /bird/dev/sda lba0 OK`` (the peer compares the sector-0
     bytes itself), ``usbinit: peer read OK`` and ``usbinit: registry online``.
  2. ``ls /bird/dev`` lists ``sda``.
  3. ``cat /bird/sys/usb/controllers/0`` prints ``xhci``.
  4. ``ls /bird/sys/usb/devices`` lists a ``usb1-`` device.

With ``--break`` the controller has no ``usb-storage`` (``USB_NO_STORAGE=1``). The probe then
requires ``usbinit: no /bird/dev/sda``, an ``ls /bird/dev`` without ``sda`` and no ``blkread:``
line. The probe exits 0 only when every expectation of the chosen mode holds.

Zero 2 W has no shell in its initrd. ``qemu-zero2w-usb-bot.py`` covers its registry and peer.

Env: QEMU_AARCH64, QEMU_USB_VFS_TIMEOUT (seconds, default 60), USB_HUB=1, USB_HUB_PORT,
STRICT_QEMU=1.
"""

from __future__ import annotations

import os
import select
import subprocess
import sys
import time

from qemu_common import find_qemu, repo_root, stop_session

PROMPT = b"bsh> "


class Probe:
    """A QEMU child with a growing serial buffer and a read cursor."""

    def __init__(self, proc: subprocess.Popen, timeout: float) -> None:
        self.proc = proc
        self.timeout = timeout
        self.data = bytearray()
        self.cursor = 0

    def until(self, marker: bytes) -> bytes:
        """Returns the bytes after the cursor up to ``marker`` and moves the cursor past it."""
        end = time.monotonic() + self.timeout
        fd = self.proc.stdout.fileno()
        while True:
            at = self.data.find(marker, self.cursor)
            if at >= 0:
                chunk = bytes(self.data[self.cursor : at])
                self.cursor = at + len(marker)
                return chunk
            left = end - time.monotonic()
            if left <= 0 or not select.select([fd], [], [], left)[0]:
                raise SystemExit(
                    f"qemu-usb-vfs: timeout waiting for {marker!r}\n--- serial tail ---\n"
                    + bytes(self.data[-4000:]).decode("utf-8", errors="replace")
                )
            chunk = os.read(fd, 4096)
            if not chunk:
                raise SystemExit(
                    f"qemu-usb-vfs: QEMU ended before {marker!r}\n--- serial tail ---\n"
                    + bytes(self.data[-4000:]).decode("utf-8", errors="replace")
                )
            sys.stdout.buffer.write(chunk)
            sys.stdout.flush()
            self.data.extend(chunk)

    def run(self, line: bytes) -> bytes:
        """Sends a shell line and returns the output up to the next prompt."""
        self.proc.stdin.write(line + b"\n")
        self.proc.stdin.flush()
        return self.until(PROMPT)


def fail(why: str, probe: Probe) -> None:
    raise SystemExit(
        "qemu-usb-vfs: FAILED: "
        + why
        + "\n--- serial tail ---\n"
        + bytes(probe.data[-4000:]).decode("utf-8", errors="replace")
    )


def check_boot(probe: Probe) -> bytes:
    """Waits for the shell and fails if the kernel fell back to the recovery shell."""
    boot = probe.until(PROMPT)
    if b"service startup failed" in probe.data:
        fail("PID 0 refused the service start request (recovery shell)", probe)
    return boot


def check_storage(probe: Probe) -> None:
    boot = check_boot(probe)
    for needle in (
        b"blkread: /bird/dev/sda lba0 OK",
        b"usbinit: peer read OK",
        b"usbinit: registry online",
    ):
        if needle not in boot and needle not in probe.data:
            fail(f"missing {needle.decode()}", probe)
    listing = probe.run(b"ls /bird/dev")
    if b"sda" not in listing:
        fail("`ls /bird/dev` has no sda", probe)
    controller = probe.run(b"cat /bird/sys/usb/controllers/0")
    if b"xhci" not in controller:
        fail("`cat /bird/sys/usb/controllers/0` is not xhci", probe)
    devices = probe.run(b"ls /bird/sys/usb/devices")
    if b"usb1-" not in devices:
        fail("`ls /bird/sys/usb/devices` has no usb1- device", probe)


def check_no_storage(probe: Probe) -> None:
    check_boot(probe)
    if b"usbinit: no /bird/dev/sda" not in probe.data:
        fail("missing `usbinit: no /bird/dev/sda`", probe)
    listing = probe.run(b"ls /bird/dev")
    if b"sda" in listing:
        fail("`ls /bird/dev` lists sda without storage", probe)
    if b"blkread:" in probe.data:
        fail("blkread ran without storage", probe)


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
    timeout = float(os.environ.get("QEMU_USB_VFS_TIMEOUT", "60"))
    env = os.environ.copy()
    env["USB_XHCI"] = "1"
    env.setdefault("RTOS_KERNEL_RELEASE", "1")
    if broken:
        env["USB_NO_STORAGE"] = "1"
    cmd = [str(root / "run-bird"), "smp=2", "user=usb"]
    print("qemu-usb-vfs:", " ".join(cmd), "break" if broken else "", flush=True)
    proc = subprocess.Popen(
        cmd,
        cwd=root,
        env=env,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        start_new_session=True,
    )
    probe = Probe(proc, timeout)
    try:
        (check_no_storage if broken else check_storage)(probe)
    finally:
        stop_session(proc, quit_serial=True)
    print("qemu-usb-vfs: PASS" + (" (break-check)" if broken else ""), flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
