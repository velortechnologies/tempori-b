#!/usr/bin/env python3
"""EL0 + fixed initrd smoke for ``RTOS_BOARD=rpi-zero2w`` on QEMU ``raspi3ap``.

Builds ``userspace/zero-el0``, packs ``/sbin/init`` into a ustar, loads it at
``ZERO_INITRD_LOAD`` (0x1f000000) via ``-device loader``, and requires
``zero-el0: hello`` on serial.

See ``docs/zero2w-el0.md``.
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
from usermode1_common import write_initrd_tar

# Keep in sync with ``kernel/src/hal/rpi_zero2w/mod.rs``.
ZERO_INITRD_LOAD = 0x1F00_0000
ZERO_INITRD_MAX = 1024 * 1024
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
        tar = archive.read_bytes()
        # 8-byte LE length + ustar (matches kernel probe_fixed_zero_initrd).
        blob = tdir / "initrd.bin"
        if 8 + len(tar) > ZERO_INITRD_MAX:
            raise SystemExit(
                f"qemu-zero2w-el0: initrd {8 + len(tar)} > ZERO_INITRD_MAX"
            )
        blob.write_bytes(len(tar).to_bytes(8, "little") + tar)

        timeout = float(os.environ.get("ZERO2W_EL0_TIMEOUT", "12"))
        cmd = [
            qemu,
            "-M",
            "raspi3ap",
            "-nographic",
            "-kernel",
            str(img),
            "-device",
            f"loader,file={blob},addr={ZERO_INITRD_LOAD:#x},force-raw=on",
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
                if (
                    MARKER in out
                    and b"el0: init exit 0" in out
                    and b"Board: rpi-zero2w" in out
                    and b"0: ready" in out
                ):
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
        need = [
            b"boot OK",
            b"Board: rpi-zero2w",
            b"CurrentEL=1",
            b"mmu-a: EL1 stage-1 MMU on",
            b"usermode-1: fixed initrd",
            b"[usermode-1] /sbin/init: located, valid ELF",
            MARKER,
            b"el0: init exit 0",
            b"0: ready",
        ]
        missing = [m.decode() for m in need if m not in out]
        if missing:
            raise SystemExit(
                "qemu-zero2w-el0 FAILED; missing "
                + ", ".join(missing)
                + "\n--- serial ---\n"
                + text[-3000:]
            )
        print(
            "raspi3ap rpi-zero2w: EL0 initrd OK + zero-el0: hello + ready",
            flush=True,
        )
        return 0


if __name__ == "__main__":
    raise SystemExit(main())
