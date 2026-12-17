#!/usr/bin/env python3
"""Zero 2 W EL0 DWC2 BOT READ(10) LBA0 on QEMU ``raspi3ap``.

Same build/pack path as ``qemu-zero2w-usb-el0.py``, with ``usb-storage`` on
``usb-bus.0``, and requires:

  - ``usbd: UsbHost bound backend=Dwc2``
  - ``usbd: Dwc2 GSNPSID mediated OK``
  - ``usbd: bot sector0 OK``  (never faked — SECTOR0_MARK must match)

Env: ``QEMU_AARCH64``, ``ZERO2W_USB_BOT_TIMEOUT`` (default 90).
"""

from __future__ import annotations

import os
import select
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from qemu_common import find_qemu, repo_root
from qemu_usb import ensure_smoke_image, smoke_image_path, zero2w_usb_device_args
import io
import tarfile

ZERO_INITRD_LOAD = 0x1F00_0000
ZERO_INITRD_MAX = 1024 * 1024

NEEDLES = (
    b"Board: rpi-zero2w",
    b"usbinit: supervisor online",
    b"usbd: UsbHost bound backend=Dwc2",
    b"usbd: Dwc2 GSNPSID mediated OK",
    b"usbd: bot sector0 OK",
)


def _rustc_userspace(root: Path, tmp: Path, apps: list[str]) -> Path:
    """Build tempori rlib + named apps into ``tmp`` (same flags as ``./run``)."""
    lib = tmp / "libtempori.rlib"
    subprocess.run(
        [
            "rustc",
            "--edition",
            "2024",
            "--target",
            "aarch64-unknown-none-softfloat",
            "--crate-name",
            "tempori",
            "--crate-type",
            "rlib",
            "-C",
            "panic=abort",
            "-C",
            "opt-level=z",
            "-C",
            "embed-bitcode=yes",
            "userspace/lib.rs",
            "-o",
            str(lib),
        ],
        cwd=root,
        check=True,
    )
    for app in apps:
        src = app
        subprocess.run(
            [
                "rustc",
                "--edition",
                "2024",
                "--target",
                "aarch64-unknown-none-softfloat",
                "-C",
                "panic=abort",
                "-C",
                "opt-level=z",
                "-C",
                "lto=fat",
                "-C",
                "link-arg=-Tuserspace/init/init.ld",
                "-C",
                "link-arg=-zmax-page-size=4096",
                f"--extern=tempori={lib}",
                f"userspace/{src}/main.rs",
                "-o",
                str(tmp / app),
            ],
            cwd=root,
            check=True,
        )
    subprocess.run(
        [
            "rustc",
            "--edition",
            "2024",
            "--target",
            "aarch64-unknown-none-softfloat",
            "-C",
            "panic=abort",
            "-C",
            "opt-level=s",
            "-C",
            "link-arg=-Tuserspace/init/init.ld",
            "-C",
            "link-arg=-zmax-page-size=4096",
            "userspace/zero-el0/main.rs",
            "-o",
            str(tmp / "init"),
        ],
        cwd=root,
        check=True,
    )
    return tmp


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
    image = ensure_smoke_image(smoke_image_path(root))

    with tempfile.TemporaryDirectory(prefix="zero-usb-bot-") as tmp:
        tdir = Path(tmp)
        _rustc_userspace(root, tdir, ["usbinit", "usbd"])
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
            ):
                data = path.read_bytes()
                item = tarfile.TarInfo(name)
                item.mode = 0o755
                item.size = len(data)
                tf.addfile(item, io.BytesIO(data))
        tar = bio.getvalue()
        blob = tdir / "initrd.bin"
        if 8 + len(tar) > ZERO_INITRD_MAX:
            raise SystemExit(
                f"qemu-zero2w-usb-bot: initrd {8 + len(tar)} > ZERO_INITRD_MAX"
            )
        blob.write_bytes(len(tar).to_bytes(8, "little") + tar)

        timeout = float(os.environ.get("ZERO2W_USB_BOT_TIMEOUT", "90"))
        cmd = [
            qemu,
            "-M",
            "raspi3ap",
            "-nographic",
            "-kernel",
            str(img),
            "-device",
            f"loader,file={blob},addr={ZERO_INITRD_LOAD:#x},force-raw=on",
            *zero2w_usb_device_args(image, hub=False, readonly=True),
        ]
        proc = subprocess.Popen(
            cmd,
            cwd=root,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
        )
        assert proc.stdout is not None
        fd = proc.stdout.fileno()
        out = bytearray()
        end = time.monotonic() + timeout
        try:
            while time.monotonic() < end:
                if select.select([fd], [], [], 0.2)[0]:
                    chunk = os.read(fd, 4096)
                    if not chunk:
                        break
                    out.extend(chunk)
                if all(n in out for n in NEEDLES):
                    break
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=2)

        text = out.decode(errors="replace")
        missing = [m.decode() for m in NEEDLES if m not in out]
        if missing:
            raise SystemExit(
                "qemu-zero2w-usb-bot FAILED; missing "
                + ", ".join(missing)
                + "\n--- serial ---\n"
                + text[-6000:]
            )
        print(
            "raspi3ap rpi-zero2w: Dwc2 BOT READ(10) LBA0 OK (usbd: bot sector0 OK)",
            flush=True,
        )
        return 0


if __name__ == "__main__":
    raise SystemExit(main())
