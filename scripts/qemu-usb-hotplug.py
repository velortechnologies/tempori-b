#!/usr/bin/env python3
"""Guest probe: ``usb-storage`` is pulled and plugged again while the xHCI guest runs.

Boots ``USB_XHCI=1 ./run-bird smp=<n> user=usb`` with ``TEMPORI_USB_HOLD=1``. ``usbinit`` then keeps
a second ``blkread`` running. That client reads LBA 0 in a loop, reports a lost disk and opens the
new one in the same process. The script drives QEMU over QMP.

Every scenario requires, after each pull:

  - ``usbd: sda removed``, ``usbinit: removed /bird/dev/sda`` and ``blkread: hold gone OK``
  - no ``sda`` in ``ls /bird/dev`` and an empty ``/bird/sys/usb/devices``

and after each plug a new registration with the block count of the new medium, a passing one-shot
peer and ``blkread: hold open``. At the end the script compares the disk images and requires that
no xHCI slot leaked.

Scenarios (all by default, or name them on the command line):

  direct  sticks on root ports: pull, swap, and a pull in the middle of a transfer
  hub     the same behind a hub, then the hub itself is pulled and another hub comes
  empty   the guest boots without storage, the first stick comes later
  slow    the peer check of the boot stick takes longer than the boot request may wait
  console the shell withdraws a request that `usbinit` was about to take, then the stick is pulled

In each of them one client also exits with a read in flight, and `usbd` must survive that.

Env: QEMU_AARCH64, QEMU_USB_HOTPLUG_TIMEOUT (seconds per wait, default 60), STRICT_QEMU=1.
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from qemu_common import PROMPT, Probe, find_qemu, repo_root, stop_session
from qemu_usb import DEFAULT_IMAGE_MIB, Qmp, image_problem, slots_in_use
from qemu_usb_hotplug import BUSY_LIMIT_S, LEFT, SMALL_MIB, Guest, block_count, present

NAME = "qemu-usb-hotplug"
BUS = "xhci.0"


def names(guest: Guest, path: bytes) -> list[bytes]:
    return guest.probe.run(b"ls " + path).split()


def check_listing(guest: Guest, device: bytes | None, mib: int = 0) -> None:
    """``device`` is the expected sysfs name, or ``None`` when nothing may be listed."""
    probe = guest.probe
    listed = b"sda" in names(guest, b"/bird/dev")
    if listed != (device is not None):
        probe.fail(f"`ls /bird/dev` lists sda: {listed}")
    devices = [n for n in names(guest, b"/bird/sys/usb/devices") if n.startswith(b"usb1-")]
    want = [] if device is None else [device]
    if [d.rstrip(b"/") for d in devices] != want:
        probe.fail(f"sysfs devices are {devices}, expected {want}")
    if device is not None:
        value = probe.run(b"cat /bird/sys/usb/devices/" + device + b"/blocks").split()
        if str(block_count(mib)).encode() not in value:
            probe.fail(f"sysfs blocks is {value}, expected {block_count(mib)}")


def direct(guest: Guest) -> None:
    guest.qmp.unplug("usbmsd0")
    guest.expect_removed()
    check_listing(guest, None)

    guest.plug("small", "2", SMALL_MIB)
    guest.expect_present(SMALL_MIB)
    check_listing(guest, b"usb1-2", SMALL_MIB)
    guest.qmp.unplug("small")
    guest.expect_removed()

    guest.swap_repeatedly("2")
    guest.pull_busy("1")
    check_listing(guest, None)


def hub(guest: Guest) -> None:
    # The hub is a full-speed device: QEMU port 1 is root port 5, the first USB 2 port.
    check_listing(guest, b"usb1-5.1", DEFAULT_IMAGE_MIB)
    guest.qmp.unplug("usbmsd0")
    guest.expect_removed()
    check_listing(guest, None)

    guest.swap_repeatedly("1.3")
    guest.pull_busy("1.2")
    guest.pull_after_other_change("1.2", "1.4")

    guest.plug("small", "1.3", SMALL_MIB)
    guest.expect_present(SMALL_MIB)
    check_listing(guest, b"usb1-5.3", SMALL_MIB)

    guest.qmp.unplug("usbhub0")
    guest.expect_removed()
    check_listing(guest, None)

    guest.qmp.execute("device_add", driver="usb-hub", id="hub2", bus=BUS, port="2")
    guest.plug("last", "2.8", SMALL_MIB + 1)
    guest.expect_present(SMALL_MIB + 1)
    check_listing(guest, b"usb1-6.8", SMALL_MIB + 1)


def empty(guest: Guest) -> None:
    if b"usbinit: no /bird/dev/sda" not in guest.probe.data:
        guest.probe.fail("missing `usbinit: no /bird/dev/sda`")
    check_listing(guest, None)
    guest.plug("small", "1", SMALL_MIB)
    guest.expect_present(SMALL_MIB)
    check_listing(guest, b"usb1-1", SMALL_MIB)


def slow(guest: Guest) -> None:
    """A slow stick at boot: the shell must not wait for the whole peer check."""
    guest.probe.until(b"usbd: xhci ports")
    guest.plug("slow", "2", SMALL_MIB, bps=2048)
    guest.probe.until(PROMPT)
    guest.probe.until_all([*present(block_count(SMALL_MIB))[1:], LEFT])
    # The read of the client that left ends within 2 s. Its server must still be there.
    time.sleep(2.5)
    check_listing(guest, b"usb1-2", SMALL_MIB)
    guest.qmp.unplug("slow")
    guest.expect_removed()
    guest.plug("small", "1", SMALL_MIB + 1)
    guest.expect_present(SMALL_MIB + 1)
    check_listing(guest, b"usb1-1", SMALL_MIB + 1)


def console(guest: Guest) -> None:
    """`usbinit` serves USB events after the shell withdrew the request behind a console event."""
    guest.probe.cursor = 0
    guest.probe.until(LEFT)
    # `usbinit` reaps that client. It stalls for 6 s on the next console event.
    time.sleep(1)
    start = time.monotonic()
    if b"sda" in names(guest, b"/bird/dev"):
        guest.probe.fail("`usbinit` answered, so the request was not withdrawn")
    # The stall ends 1 s after the 5 s limit of the shell. No shell request may follow it.
    time.sleep(max(0, start + 7 - time.monotonic()))
    cursor = guest.probe.cursor
    start = time.monotonic()
    guest.qmp.unplug("usbmsd0")
    guest.probe.until(b"usbinit: removed /bird/dev/sda")
    took = time.monotonic() - start
    if took > BUSY_LIMIT_S:
        guest.probe.fail(f"`usbinit` took {took:.2f} s to see the pull")
    guest.probe.cursor = cursor
    guest.expect_removed()
    check_listing(guest, None)
    guest.plug("small", "2", SMALL_MIB)
    guest.expect_present(SMALL_MIB)
    check_listing(guest, b"usb1-2", SMALL_MIB)


# Scenario, cores, extra environment and the xHCI slots in use at the end. `usbinit`,
# `usbd` and the clients run on the last shared core. The core count changes which events of the
# supervisor fall into one wait.
SCENARIOS = {
    "direct": (direct, 4, {}, 0),
    "hub": (hub, 2, {"USB_HUB": "1"}, 2),
    "empty": (empty, 4, {"USB_NO_STORAGE": "1"}, 1),
    "slow": (slow, 2, {"USB_NO_STORAGE": "1"}, 1),
    "console": (console, 2, {"TEMPORI_SLOW_CONSOLE": "1"}, 1),
}


def run(name: str, root: Path, timeout: float) -> None:
    scenario, cores, extra, slots = SCENARIOS[name]
    # A unix socket path has a short limit, so the directory sits in /tmp.
    with tempfile.TemporaryDirectory(prefix="usb-hp-", dir="/tmp") as directory:
        tmp = Path(directory)
        env = os.environ.copy()
        env.update(
            USB_XHCI="1",
            USB_IMAGE=str(tmp / "boot.img"),
            USB_RW="1",
            USB_QMP=str(tmp / "qmp"),
            USB_TRACE=str(tmp / "trace"),
            TEMPORI_USB_HOLD="1",
            **extra,
        )
        cmd = [str(root / "run-bird"), f"smp={cores}", "user=usb"]
        print(f"{NAME}: {name}:", " ".join(cmd), flush=True)
        proc = subprocess.Popen(
            cmd,
            cwd=root,
            env=env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        probe = Probe(NAME, proc, timeout)
        try:
            if name != "slow":
                probe.until(PROMPT)
            if "USB_NO_STORAGE" not in extra:
                # The holding client starts after the shell.
                probe.cursor = 0
                probe.until(b"blkread: hold open blocks=16384")
                probe.cursor = len(probe.data)
            guest = Guest(probe, Qmp(tmp / "qmp"), tmp, BUS)
            scenario(guest)
            guest.check_health()
        finally:
            stop_session(proc, quit_serial=True)
        if "USB_NO_STORAGE" not in extra:
            guest.written.append((tmp / "boot.img", DEFAULT_IMAGE_MIB))
        for image, mib in guest.written:
            problem = image_problem(image, written=True, size_mib=mib)
            if problem:
                probe.fail(f"{image.name}: {problem}")
        used = slots_in_use((tmp / "trace").read_text())
        if used != slots:
            probe.fail(f"{used} xHCI slots in use at the end, expected {slots}")
    print(f"{NAME}: PASS ({name})", flush=True)


def main() -> int:
    if find_qemu() is None:
        msg = f"{NAME}: QEMU missing; set QEMU_AARCH64 or install qemu-system-aarch64"
        if os.environ.get("STRICT_QEMU", "") in ("1", "true", "yes"):
            raise SystemExit(msg)
        print(msg + " (skip)", file=sys.stderr)
        return 0
    names = sys.argv[1:] or list(SCENARIOS)
    unknown = [n for n in names if n not in SCENARIOS]
    if unknown:
        raise SystemExit(f"{NAME}: unknown scenario {unknown[0]}; use {', '.join(SCENARIOS)}")
    timeout = float(os.environ.get("QEMU_USB_HOTPLUG_TIMEOUT", "60"))
    for name in names:
        run(name, repo_root(), timeout)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
