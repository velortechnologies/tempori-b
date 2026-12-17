#!/usr/bin/env python3
"""EL0 + DTB initrd smoke for ``RTOS_BOARD=rpi-zero2w`` on QEMU ``raspi3ap``.

Builds ``userspace/zero-el0``, packs ``/sbin/init`` into a ustar, boots it with
``-dtb``, ``-initrd`` and ``-append user=init``, and requires
``zero-el0: hello`` on serial.

See ``docs/zero2w-el0.md``.
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
from pathlib import Path

from qemu_common import find_qemu, repo_root
from qemu_zero2w import build_dtb, check_serial, run_serial, zero2w_qemu_argv
from usermode1_common import write_initrd_tar

MARKER = b"zero-el0: hello"


def build_zero_el0(root: Path, out: Path) -> None:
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
            str(out),
        ],
        cwd=root,
        check=True,
    )


def main() -> int:
    root = repo_root()
    qemu = find_qemu()
    if qemu is None:
        raise SystemExit("qemu-zero2w-el0: QEMU missing; set QEMU_AARCH64")

    # Kernel image (objcopy) via existing Zero boot helper.
    subprocess.run(
        [sys.executable, str(root / "scripts/qemu-zero2w-boot.py"), "build"],
        cwd=root,
        check=True,
    )
    img = root / "target" / "zero2w-kernel.img"
    if not img.is_file():
        raise SystemExit(f"qemu-zero2w-el0: missing {img}")

    with tempfile.TemporaryDirectory(prefix="zero-el0-") as tmp:
        tdir = Path(tmp)
        exe = tdir / "zero-el0"
        archive = tdir / "initrd.tar"
        build_zero_el0(root, exe)
        write_initrd_tar(str(archive), exe.read_bytes())
        dtb = build_dtb(tdir / "zero2w.dtb")

        timeout = float(os.environ.get("ZERO2W_EL0_TIMEOUT", "12"))
        cmd = zero2w_qemu_argv(img, dtb, archive, "user=init", qemu=qemu)
        need = [
            b"boot OK",
            b"Board: rpi-zero2w",
            b"CurrentEL=1",
            b"mmu-a: EL1 stage-1 MMU on",
            b"[usermode-1] /sbin/init: located, valid ELF",
            MARKER,
            b"el0: init exit 0",
            b"0: ready",
        ]
        serial, missing = run_serial(cmd, root, need, timeout)
        check_serial("qemu-zero2w-el0", serial, missing)
        print(
            "raspi3ap rpi-zero2w: EL0 initrd OK + zero-el0: hello + ready",
            flush=True,
        )
        return 0


if __name__ == "__main__":
    raise SystemExit(main())
