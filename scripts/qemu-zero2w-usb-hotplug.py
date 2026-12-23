#!/usr/bin/env python3
"""Zero 2 W hotplug: ``usb-storage`` is pulled and plugged again on the DWC2 port of ``raspi3ap``.

The same checks as ``qemu-usb-hotplug.py`` without a shell: pull, swap while the guest is stopped,
and a pull in the middle of a transfer. A plug after that last pull is not covered, because QEMU
aborts there. The last run boots without storage. After each run the
script compares the images and checks that every new device starts with DATA0.

Env: QEMU_AARCH64, QEMU_USB_HOTPLUG_TIMEOUT (seconds per wait, default 60).
"""

from __future__ import annotations

import os
import subprocess
import tempfile
import time
from pathlib import Path

from qemu_common import Probe, find_qemu, repo_root, stop_session
from qemu_usb import (
    DEFAULT_IMAGE_MIB,
    Qmp,
    ensure_smoke_image,
    image_problem,
    zero2w_usb_device_args,
)
from qemu_usb_hotplug import REMOVED, SMALL_MIB, Guest, block_count, present
from qemu_zero2w import (
    build_dtb,
    build_kernel_img,
    build_usb_initrd,
    next_out_toggle,
    toggle_problem,
    toggle_trace_args,
    zero2w_qemu_argv,
)

NAME = "qemu-zero2w-usb-hotplug"
BUS = "usb-bus.0"
ODD_TRIES = 200


def swap_on_odd_toggle(guest: Guest) -> None:
    """Swaps the stick while the next bulk OUT packet is DATA1.

    The smoke run of the peer moves an even number of packets. After it the toggle is DATA0 again,
    so a driver that keeps the toggle of the old device would pass.
    """
    guest.plug("even", "1", SMALL_MIB)
    guest.expect_present(SMALL_MIB)
    for _ in range(ODD_TRIES):
        with guest.qmp.frozen():
            odd = next_out_toggle((guest.tmp / "trace").read_text()) == 1
            if odd:
                guest.qmp.unplug("even")
                guest.plug("odd", "1", SMALL_MIB + 1)
        if odd:
            break
        time.sleep(0.01)
    else:
        guest.probe.fail("the client never left the bulk OUT toggle at DATA1")
    guest.probe.until_all(REMOVED + present(block_count(SMALL_MIB + 1)))
    guest.qmp.unplug("odd")
    guest.expect_removed()


def with_storage(guest: Guest) -> None:
    guest.expect_present(DEFAULT_IMAGE_MIB)
    guest.written.append((guest.tmp / "boot.img", DEFAULT_IMAGE_MIB))
    guest.qmp.unplug("usbmsd0")
    guest.expect_removed()
    guest.swap_repeatedly("1")
    swap_on_odd_toggle(guest)
    # Last step: QEMU `dwc2_detach` does not cancel the packet in flight. The next use of the
    # channel then ends in an assertion of QEMU, whatever the guest does.
    guest.pull_busy("1")


def empty(guest: Guest) -> None:
    guest.probe.until(b"usbinit: no /bird/dev/sda")
    guest.plug("small", "1", SMALL_MIB)
    guest.expect_present(SMALL_MIB)


def run_scenarios(root: Path, qemu: str, img: Path, initrd: Path) -> None:
    timeout = float(os.environ.get("QEMU_USB_HOTPLUG_TIMEOUT", "60"))
    # `usbd` and its clients run on the last shared core. The device IRQ arrives on core 1, so two
    # cores test the local delivery and four cores the remote one.
    for scenario, cores in ((with_storage, 2), (with_storage, 4), (empty, 4)):
        # A unix socket path has a short limit, so the directory sits in /tmp.
        with tempfile.TemporaryDirectory(prefix="usb-hp-", dir="/tmp") as directory:
            tmp = Path(directory)
            extra = ["-qmp", f"unix:{tmp / 'qmp'},server=on,wait=off"]
            extra += toggle_trace_args(tmp / "trace")
            if scenario is with_storage:
                image = ensure_smoke_image(tmp / "boot.img")
                extra += zero2w_usb_device_args(image, readonly=False)
            dtb = build_dtb(tmp / "zero2w.dtb")
            bootargs = f"smp={cores} user=usb"
            cmd = zero2w_qemu_argv(img, dtb, initrd, bootargs, extra, qemu=qemu)
            proc = subprocess.Popen(
                cmd,
                cwd=root,
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                start_new_session=True,
            )
            probe = Probe(NAME, proc, timeout)
            try:
                guest = Guest(probe, Qmp(tmp / "qmp"), tmp, BUS)
                scenario(guest)
                guest.check_health()
                # QEMU ends by itself, so the trace and the images are complete.
                guest.qmp.execute("quit")
            finally:
                stop_session(proc)
            for image, mib in guest.written:
                problem = image_problem(image, written=True, size_mib=mib)
                if problem:
                    probe.fail(f"{image.name}: {problem}")
            problem = toggle_problem((tmp / "trace").read_text())
            if problem:
                probe.fail(problem)
        print(f"{NAME}: PASS ({scenario.__name__}, smp={cores})", flush=True)


def main() -> int:
    root = repo_root()
    qemu = find_qemu()
    if qemu is None:
        raise SystemExit(f"{NAME}: QEMU missing; set QEMU_AARCH64")
    img = build_kernel_img(root)
    with tempfile.TemporaryDirectory(prefix="usb-hp-initrd-") as directory:
        initrd = build_usb_initrd(root, Path(directory), cfgs={"usbinit": "usb_hold"})
        run_scenarios(root, qemu, img, initrd)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
