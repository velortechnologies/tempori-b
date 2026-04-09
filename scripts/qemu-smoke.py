#!/usr/bin/env python3
"""Boot `kernel` under QEMU `virt`, capture PL011 serial to a temp file, assert boot strings + threading demo (A/B lines).

Without `qemu-system-aarch64` on PATH (or `QEMU_AARCH64`), exits 0 with a warning so host-only
workflows still pass; set `STRICT_QEMU=1` to fail hard if QEMU is missing.
"""

from __future__ import annotations

import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

from qemu_common import find_qemu, kernel_elf, qemu_machine, repo_root


def main() -> int:
    root = repo_root()
    kernel = kernel_elf(root)
    qemu = find_qemu()
    if qemu is None:
        msg = "qemu-smoke: QEMU missing; set QEMU_AARCH64 or install qemu-system-aarch64"
        if os.environ.get("STRICT_QEMU") == "1":
            print(msg, file=sys.stderr)
            return 1
        print(f"{msg} (STRICT_QEMU=1 to fail)")
        return 0

    subprocess.run(
        ["cargo", "build", "-p", "kernel", "--target", "aarch64-unknown-none-softfloat"],
        cwd=root,
        check=True,
    )
    if not kernel.is_file():
        print(f"qemu-smoke: kernel binary missing: {kernel}", file=sys.stderr)
        return 1

    timeout = float(os.environ.get("QEMU_SMOKE_TIMEOUT", "12"))
    with tempfile.NamedTemporaryFile(prefix="rtos-serial-", delete=False) as f:
        serial_path = f.name

    machine = qemu_machine()
    cmd = [
        qemu,
        "-M",
        machine,
        "-cpu",
        "cortex-a72",
        "-display",
        "none",
        "-serial",
        f"file:{serial_path}",
        "-kernel",
        str(kernel),
    ]
    try:
        subprocess.run(cmd, cwd=root, check=False, timeout=timeout)
    except subprocess.TimeoutExpired:
        pass

    data = Path(serial_path).read_bytes()
    Path(serial_path).unlink(missing_ok=True)
    text = data.decode("utf-8", errors="replace")

    if "rtos stage0: boot OK" not in text:
        print("qemu-smoke: missing boot banner", file=sys.stderr)
        print(text[-4000:], file=sys.stderr)
        return 1
    if not re.search(r"CurrentEL=1\b", text):
        print("qemu-smoke: missing EL1 CurrentEL line", file=sys.stderr)
        print(text[-4000:], file=sys.stderr)
        return 1
    if text.count("A\n") < 2 or text.count("B\n") < 2:
        print(
            "qemu-smoke: expected multiple A/B lines from kernel threads (no ordering check)",
            file=sys.stderr,
        )
        print(text[-4000:], file=sys.stderr)
        return 1

    print("qemu-smoke: ok")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
