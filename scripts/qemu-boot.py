#!/usr/bin/env python3
"""Build (unless NO_BUILD=1) and run the kernel under QEMU with serial on stdio (-nographic).

Extra CLI arguments are joined with spaces and passed to QEMU as **`-append`** (DTB
`/chosen/bootargs`), e.g. `python3 scripts/qemu-boot.py mode=test-timer`.

Env:
  NO_BUILD=1 — skip `cargo build`
  RTOS_KERNEL_RELEASE=1 — `cargo build --release` and run `target/.../release/kernel`

Exit with an error if QEMU is missing (no silent skip — this target is for humans).
"""

from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

from qemu_common import find_qemu, kernel_elf, qemu_machine, repo_root


def main() -> int:
    root = repo_root()
    qemu = find_qemu()
    if qemu is None:
        print(
            "qemu-boot: QEMU missing; set QEMU_AARCH64 or install qemu-system-aarch64",
            file=sys.stderr,
        )
        return 1

    release = os.environ.get("RTOS_KERNEL_RELEASE") == "1"
    if os.environ.get("NO_BUILD") != "1":
        cmd = [
            "cargo",
            "build",
            "-p",
            "kernel",
            "--target",
            "aarch64-unknown-none-softfloat",
        ]
        if release:
            cmd.append("--release")
        subprocess.run(cmd, cwd=root, check=True)

    elf = kernel_elf(root, release=release)
    if not elf.is_file():
        print(f"qemu-boot: kernel binary missing: {elf}", file=sys.stderr)
        return 1

    machine = qemu_machine()
    cmd = [
        qemu,
        "-M",
        machine,
        "-cpu",
        "cortex-a72",
        "-nographic",
        "-kernel",
        str(elf),
    ]
    append = " ".join(sys.argv[1:]).strip()
    if append:
        cmd.extend(["-append", append])
    return subprocess.run(cmd, cwd=root).returncode


if __name__ == "__main__":
    raise SystemExit(main())
