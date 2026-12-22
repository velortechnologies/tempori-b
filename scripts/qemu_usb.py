"""QEMU USB helpers for Tempori-B host bring-up (Zero 2 W / DWC2 and virt xHCI)."""

from __future__ import annotations

import json
import re
import socket
import time
from collections.abc import Iterator
from contextlib import contextmanager
from pathlib import Path

from qemu_common import repo_root

# Known marker at LBA 0 for BOT READ(10) smoke (ASCII, padded to 512).
SECTOR0_MARK = b"TEMPORI-USB-SECTOR0"
SECTOR1_MARK = b"TEMPORI-USB-SECTOR1"

# Write check of userspace/blkread: first block, block count and data (`scratch_pattern`).
SCRATCH_LBA = 64
SCRATCH_BLOCKS = 11

DEFAULT_IMAGE = "target/usb-smoke.img"
DEFAULT_IMAGE_MIB = 8


def smoke_image_path(root: Path | None = None) -> Path:
    return (root or repo_root()) / DEFAULT_IMAGE


def ensure_smoke_image(
    path: Path | None = None,
    *,
    size_mib: int = DEFAULT_IMAGE_MIB,
) -> Path:
    """Create or refresh a small raw disk with known sector markers."""
    if size_mib < 1:
        raise ValueError("size_mib must be >= 1")
    out = path or smoke_image_path()
    out.parent.mkdir(parents=True, exist_ok=True)
    size = size_mib << 20
    data = bytearray(size)
    data[0:512] = SECTOR0_MARK.ljust(512, b"\0")
    data[512:1024] = SECTOR1_MARK.ljust(512, b"\0")
    out.write_bytes(data)
    return out


def scratch_pattern() -> bytes:
    """Bytes that ``blkread`` writes at ``SCRATCH_LBA``. Must match ``pattern()`` there."""
    return bytes((i // 512 * 31 + i % 251) & 0xFF for i in range(SCRATCH_BLOCKS * 512))


def image_problem(
    image: Path, *, written: bool, size_mib: int = DEFAULT_IMAGE_MIB
) -> str | None:
    """Compare the whole image after a guest run. ``None`` when every byte is as expected.

    ``written`` expects the scratch pattern and otherwise an untouched smoke image.
    """
    want = bytearray(size_mib << 20)
    want[0:512] = SECTOR0_MARK.ljust(512, b"\0")
    want[512:1024] = SECTOR1_MARK.ljust(512, b"\0")
    if written:
        at = SCRATCH_LBA * 512
        want[at : at + SCRATCH_BLOCKS * 512] = scratch_pattern()
    have = image.read_bytes()
    if len(have) != len(want):
        return f"image size is {len(have)}, expected {len(want)}"
    if have == want:
        return None
    bad = [n for n in range(len(want) // 512) if have[n * 512 :][:512] != want[n * 512 :][:512]]
    return f"image differs in {len(bad)} blocks, first LBA {bad[0]}"


class QmpError(RuntimeError):
    """QEMU refused a command."""


class Qmp:
    """QMP client that plugs and unplugs ``usb-storage`` while the guest runs."""

    def __init__(self, path: Path, timeout: float = 20) -> None:
        self.events: list[str] = []
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.settimeout(timeout)
        end = time.monotonic() + timeout
        while True:
            try:
                self.sock.connect(str(path))
                break
            except (FileNotFoundError, ConnectionRefusedError):
                if time.monotonic() >= end:
                    raise
                time.sleep(0.05)
        self.lines = self.sock.makefile("r", encoding="utf-8")
        self._next()  # greeting
        self.execute("qmp_capabilities")

    def _next(self) -> dict:
        line = self.lines.readline()
        if not line:
            raise QmpError("QEMU closed the QMP socket")
        return json.loads(line)

    def execute(self, command: str, **arguments) -> object:
        """Runs one command and returns its result. Events that come first are kept."""
        request = {"execute": command, "arguments": arguments}
        self.sock.sendall(json.dumps(request).encode() + b"\n")
        while True:
            reply = self._next()
            if "event" in reply:
                self._note(reply)
            elif "error" in reply:
                raise QmpError(f"{command}: {reply['error']['desc']}")
            else:
                return reply["return"]

    @contextmanager
    def frozen(self) -> Iterator[Qmp]:
        """Stops the guest for the block, so it sees all changes of the block at once."""
        self.execute("stop")
        yield self
        self.execute("cont")

    def _note(self, event: dict) -> None:
        if event["event"] == "DEVICE_DELETED":
            self.events.append(event["data"].get("device", ""))

    def plug(
        self, name: str, image: Path, *, bus: str, port: str, bps: int | None = None
    ) -> None:
        """Attaches ``image`` as the stick ``name``.

        ``bps`` limits the medium in bytes per second, 0 means no limit yet. Only a stick with
        ``bps`` can use :meth:`throttle`.
        """
        self.execute(
            "blockdev-add",
            **{
                "node-name": f"{name}-raw",
                "driver": "raw",
                "file": {"driver": "file", "filename": str(image)},
            },
        )
        node = f"{name}-raw"
        if bps is not None:
            limits = {"bps-total": bps}
            self.execute("object-add", **{"qom-type": "throttle-group", "id": f"{name}-tg", "limits": limits})
            node = f"{name}-slow"
            self.execute(
                "blockdev-add",
                **{"node-name": node, "driver": "throttle", "throttle-group": f"{name}-tg", "file": f"{name}-raw"},
            )
        self.execute("device_add", driver="usb-storage", id=name, drive=node, bus=bus, port=port)

    def throttle(self, name: str, bps: int) -> None:
        """Changes the speed limit of the stick ``name``."""
        limits = {"bps-total": bps}
        self.execute("qom-set", path=f"/objects/{name}-tg", property="limits", value=limits)

    def unplug(self, name: str) -> None:
        """Pulls the device ``name`` and waits until QEMU deleted it."""
        self.execute("device_del", id=name)
        while name not in self.events:
            reply = self._next()
            if "event" in reply:
                self._note(reply)
        self.events.remove(name)


def slots_in_use(trace: str) -> int:
    """Device slots that are still enabled at the end of a ``usb_xhci_slot_*`` trace."""
    used: set[str] = set()
    for action, slot in re.findall(r"usb_xhci_slot_(enable|disable) slotid (\d+)", trace):
        if action == "enable":
            used.add(slot)
        else:
            used.discard(slot)
    return len(used)


def zero2w_machine() -> str:
    """Closest QEMU stand-in for Raspberry Pi Zero 2 W (DWC2, 512 MiB, 4x A53)."""
    return "raspi3ap"


def zero2w_usb_device_args(
    image: Path,
    *,
    hub: bool = False,
    readonly: bool = True,
) -> list[str]:
    """Attach usb-storage to the onboard dwc2 (`usb-bus.0`) on raspi3ap/raspi3b."""
    drive = (
        f"if=none,id=usbstick,format=raw,file={image}"
        + (",readonly=on" if readonly else "")
    )
    args = ["-drive", drive]
    if hub:
        args.extend(
            [
                "-device",
                "usb-hub,bus=usb-bus.0,port=1,id=usbhub0",
                "-device",
                "usb-storage,bus=usb-bus.0,port=1.1,drive=usbstick,id=usbmsd0",
            ]
        )
    else:
        args.extend(
            [
                "-device",
                "usb-storage,bus=usb-bus.0,port=1,drive=usbstick,id=usbmsd0",
            ]
        )
    return args


def virt_xhci_usb_device_args(
    image: Path,
    *,
    hub: bool = False,
    hub_port: int = 1,
    readonly: bool = True,
    storage: bool = True,
) -> list[str]:
    """Attach qemu-xhci + usb-storage on QEMU `virt` (Pi 4 / VL805 path stand-in).

    With ``hub``, the storage sits on port ``hub_port`` (1..=8) of a ``usb-hub``.
    With ``storage=False`` only the controller is attached (break-check topology).
    """
    if hub and not 1 <= hub_port <= 8:
        raise ValueError(f"hub_port must be 1..=8, got {hub_port}")
    drive = (
        f"if=none,id=usbstick,format=raw,file={image}"
        + (",readonly=on" if readonly else "")
    )
    args = [
        "-device",
        "qemu-xhci,id=xhci",
        "-drive",
        drive,
    ]
    if not storage:
        return args
    if hub:
        args.extend(
            [
                "-device",
                "usb-hub,bus=xhci.0,port=1,id=usbhub0",
                "-device",
                f"usb-storage,bus=xhci.0,port=1.{hub_port},drive=usbstick,id=usbmsd0",
            ]
        )
    else:
        args.extend(
            [
                "-device",
                "usb-storage,bus=xhci.0,port=1,drive=usbstick,id=usbmsd0",
            ]
        )
    return args
