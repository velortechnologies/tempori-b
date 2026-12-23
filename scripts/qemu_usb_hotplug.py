"""Checks shared by the USB hotplug tests of ``virt`` and the Zero 2 W."""

from __future__ import annotations

import time
from pathlib import Path

from qemu_common import Probe
from qemu_usb import Qmp, ensure_smoke_image

# Size of the replacement stick. It differs from the boot stick, so a stale capacity shows.
SMALL_MIB = 4
SWAPS = 5
# A pull in the middle of a transfer must not wait for the 2 s watchdog of `usbd`.
BUSY_LIMIT_S = 1.5
# Lines that no scenario may cause.
TROUBLE = [
    b"panic",
    b"usbinit: usbd stopped",
    b"usbinit: hold client stopped",
    b"usbinit: peer read failed",
    b"service startup failed",
    b"Disable Slot failed",
    b"transfer timeout",
    b"ch timeout",
]
# The second client of the first disk exits with a read in flight.
LEFT = b"blkread: left a read in flight"
REMOVED = [b"usbd: sda removed", b"usbinit: removed /bird/dev/sda", b"blkread: hold gone OK"]


def block_count(mib: int) -> int:
    return (mib << 20) // 512


def present(blocks: int) -> list[bytes]:
    """Lines after a plug: registration, one-shot peer and the holding client."""
    count = str(blocks).encode()
    return [
        b"usbinit: registered /bird/dev/sda blocks=" + count + b"\n",
        b"usbinit: peer read OK",
        b"blkread: hold open blocks=" + count + b"\n",
    ]


class Guest:
    """The running guest, its QMP socket and the images of the plugged sticks."""

    def __init__(self, probe: Probe, qmp: Qmp, tmp: Path, bus: str) -> None:
        self.probe = probe
        self.qmp = qmp
        self.tmp = tmp
        self.bus = bus
        # Images that passed the write check of the peer, with their size in MiB.
        self.written: list[tuple[Path, int]] = []

    def plug(self, name: str, port: str, mib: int, *, bps: int | None = None) -> None:
        image = ensure_smoke_image(self.tmp / f"{name}.img", size_mib=mib)
        self.qmp.plug(name, image, bus=self.bus, port=port, bps=bps)
        if not bps:
            self.written.append((image, mib))

    def check_health(self) -> None:
        """No service may have failed, even when the disk came back."""
        self.probe.cursor = 0
        self.probe.until(LEFT)
        for line in TROUBLE:
            if line in self.probe.data:
                self.probe.fail(f"the log has `{line.decode()}`")

    def expect_removed(self) -> None:
        self.probe.until_all(REMOVED)

    def expect_present(self, mib: int) -> None:
        self.probe.until_all(present(block_count(mib)))

    def swap_repeatedly(self, port: str) -> None:
        """Swaps the stick while the guest is stopped, so the guest never sees an empty port."""
        self.plug("swap0", port, SMALL_MIB)
        self.expect_present(SMALL_MIB)
        for n in range(1, SWAPS):
            with self.qmp.frozen():
                self.qmp.unplug(f"swap{n - 1}")
                self.plug(f"swap{n}", port, SMALL_MIB + n)
            self.probe.until_all(REMOVED + present(block_count(SMALL_MIB + n)))
        self.qmp.unplug(f"swap{SWAPS - 1}")
        self.expect_removed()

    def pull_busy(self, port: str) -> None:
        """Pulls a stick in the middle of a transfer of the holding client.

        The client shares its core with `usbd`. An interrupt that `usbd` leaves active can keep
        `usbd` running, and then `hold gone OK` never comes.
        """
        self.plug("slow", port, SMALL_MIB, bps=0)
        self.expect_present(SMALL_MIB)
        # 512 B/s: one block takes 1 s, so a transfer is in flight at any time.
        self.qmp.throttle("slow", 512)
        time.sleep(1)
        start = time.monotonic()
        self.qmp.unplug("slow")
        self.probe.until(b"usbd: sda removed")
        took = time.monotonic() - start
        if took > BUSY_LIMIT_S:
            self.probe.fail(f"the pull during a transfer took {took:.2f} s")
        self.probe.until_all(REMOVED[1:])

    def pull_after_other_change(self, port: str, other: str) -> None:
        """Pulls a stick in the transfer in which another port of the hub changed."""
        self.plug("shared", port, SMALL_MIB, bps=0)
        self.expect_present(SMALL_MIB)
        # 512 B/s: one block takes 1 s, so both changes fall into one transfer.
        self.qmp.throttle("shared", 512)
        time.sleep(1)
        self.qmp.execute("device_add", driver="usb-kbd", id="kbd", bus=self.bus, port=other)
        time.sleep(0.05)
        start = time.monotonic()
        self.qmp.unplug("shared")
        self.expect_removed()
        # `hold gone OK` comes 1 s after the first refused request.
        took = time.monotonic() - start - 1
        if took > BUSY_LIMIT_S:
            self.probe.fail(f"the pull after a change on another port took {took:.2f} s")
        self.qmp.unplug("kbd")
