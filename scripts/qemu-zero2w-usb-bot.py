#!/usr/bin/env python3
"""Zero 2 W EL0 DWC2 BOT READ(10) LBA0 on QEMU ``raspi3ap``.

Same build/pack path as ``qemu-zero2w-usb-el0.py``, with ``usb-storage`` on
``usb-bus.0``, and requires:

  - ``usbd: UsbHost bound backend=Dwc2``
  - ``usbd: regs mapped`` and ``usbd: dwc2 GSNPSID=0x4f54``
  - ``usbd: msd if=0 in=0x81 out=0x02``  (endpoints parsed from the descriptors)
  - ``blkread:`` lines  (the peer compares the bytes itself, never faked)

Boots twice: with a read-only medium, then with a writable one. The script compares the whole
image after each run and checks the DATA0/DATA1 sequence in a QEMU register trace.

Env: ``QEMU_AARCH64``, ``ZERO2W_USB_BOT_TIMEOUT`` (default 90).
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
from pathlib import Path

from el0_build import build_userspace, build_zero_init
from qemu_common import find_qemu, repo_root, require_irq_wakes
from qemu_zero2w import (
    build_dtb,
    check_serial,
    run_serial,
    toggle_problem,
    toggle_trace_args,
    zero2w_qemu_argv,
)
from qemu_usb import ensure_smoke_image, image_problem, zero2w_usb_device_args
import io
import tarfile

NEEDLES = (
    b"Board: rpi-zero2w",
    b"usbinit: supervisor online",
    b" (dma-ranges)",
    b"usbd: UsbHost bound backend=Dwc2",
    b"usbd: regs mapped",
    b"usbd: dwc2 GSNPSID=0x4f54",
    b"usbd: msd if=0 in=0x81 out=0x02",
    b"usbd: msc ready blocks=16384 block=512",
    b"usbd: registered sda",
    b"usbd: ready",
    b"usbinit: registered /bird/dev/sda blocks=16384",
    b"blkread: /bird/dev/sda lba0 OK",
    b"blkread: page read via bpoll OK",
    b"blkread: range OK",
    b"usbinit: peer read OK",
)


def build_kernel_img(root: Path) -> Path:
    release = os.environ.get("RTOS_KERNEL_RELEASE") == "1"
    cmd = [
        "cargo",
        "build",
        "-p",
        "kernel",
        "--target",
        "aarch64-unknown-none-softfloat",
        "--features",
        "smp",
    ]
    if release:
        cmd.append("--release")
    env = dict(os.environ, RTOS_BOARD="rpi-zero2w")
    subprocess.run(cmd, cwd=root, check=True, env=env)
    subprocess.run(
        [sys.executable, str(root / "scripts/qemu-zero2w-boot.py"), "build"],
        cwd=root,
        check=True,
        env=dict(env, NO_BUILD="1"),
    )
    img = root / "target" / "zero2w-kernel.img"
    if not img.is_file():
        raise SystemExit(f"qemu-zero2w-usb-bot: missing {img}")
    return img


def main() -> int:
    root = repo_root()
    qemu = find_qemu()
    if qemu is None:
        raise SystemExit("qemu-zero2w-usb-bot: QEMU missing; set QEMU_AARCH64")

    img = build_kernel_img(root)

    with tempfile.TemporaryDirectory(prefix="zero-usb-bot-") as tmp:
        tdir = Path(tmp)
        build_userspace(
            root,
            tdir,
            ["usbinit", "usbd", "blkread"],
            warnings_as_errors={"usbinit", "usbd", "blkread"},
        )
        build_zero_init(root, tdir)
        bio = io.BytesIO()
        with tarfile.open(fileobj=bio, mode="w:", format=tarfile.USTAR_FORMAT) as tf:
            for name in ("bin/", "sbin/"):
                folder = tarfile.TarInfo(name)
                folder.type = tarfile.DIRTYPE
                folder.mode = 0o755
                tf.addfile(folder)
            for name, path in (
                ("sbin/init", tdir / "init"),
                ("sbin/usbinit", tdir / "usbinit"),
                ("sbin/usbd", tdir / "usbd"),
                ("sbin/blkread", tdir / "blkread"),
            ):
                data = path.read_bytes()
                item = tarfile.TarInfo(name)
                item.mode = 0o755
                item.size = len(data)
                tf.addfile(item, io.BytesIO(data))
        initrd = tdir / "initrd.tar"
        initrd.write_bytes(bio.getvalue())
        dtb = build_dtb(tdir / "zero2w.dtb")

        timeout = float(os.environ.get("ZERO2W_USB_BOT_TIMEOUT", "90"))
        for writable in (False, True):
            image = ensure_smoke_image(tdir / "disk.img")
            trace = tdir / "dwc2.trace"
            cmd = zero2w_qemu_argv(
                img,
                dtb,
                initrd,
                "smp=2 user=usb",
                # Direct attach only: DWC2 split transactions (hub BOT) are out of scope.
                zero2w_usb_device_args(image, hub=False, readonly=not writable)
                + toggle_trace_args(trace),
                qemu=qemu,
            )
            last = b"blkread: write OK" if writable else b"blkread: write protected OK"
            serial, missing = run_serial(cmd, root, (*NEEDLES, last), timeout)
            check_serial("qemu-zero2w-usb-bot", serial, missing)
            require_irq_wakes("qemu-zero2w-usb-bot", serial)
            problem = image_problem(image, written=writable) or toggle_problem(trace.read_text())
            if problem:
                raise SystemExit(f"qemu-zero2w-usb-bot: FAILED: {problem}")
            print(
                "raspi3ap rpi-zero2w: Dwc2 block device OK "
                + ("(writable, image compared)" if writable else "(read-only, image unchanged)"),
                flush=True,
            )
        return 0


if __name__ == "__main__":
    raise SystemExit(main())
