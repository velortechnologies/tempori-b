"""QEMU ``virt`` + bare ELF ``-kernel``: ``-initrd`` does not add ``linux,initrd-*`` to ``/chosen``.

Use ``dumpdtb`` + ``fdtput`` + ``-device loader`` so the guest sees the Linux initrd DT contract
(``rtos/meetings/usermode-1``). Shared by ``qemu-boot.py`` and ``qemu-smoke.py``.
"""

from __future__ import annotations

import shutil
import subprocess
from pathlib import Path

# Fixed 47 MiB offset from virt RAM base; validate against the chosen bank.
INITRD_PHYS_LOAD = 0x42F00000


def merge_virt_dtb_initrd_chosen(
    qemu: str,
    machine: str,
    base_dtb: Path,
    merged_dtb: Path,
    initrd: Path,
    *,
    cpus: int = 1,
    uart1: bool = False,
    mem_mb: int = 64,
    load_addr: int = INITRD_PHYS_LOAD,
) -> None:
    """Patch ``/chosen`` ``linux,initrd-start`` / ``linux,initrd-end`` (needs ``fdtput`` from dtc)."""
    fdtput = shutil.which("fdtput")
    if not fdtput:
        raise FileNotFoundError("fdtput not on PATH (install device-tree-compiler / dtc)")
    subprocess.run(
        [
            qemu,
            "-M",
            machine,
            "-smp", str(cpus),
            *(["-serial", "null", "-serial", "null"] if uart1 else []),
            "-cpu", "cortex-a72",
            "-m", str(mem_mb),
            "-display",
            "none",
            "-machine",
            f"dumpdtb={base_dtb}",
        ],
        check=True,
        capture_output=True,
        timeout=60,
    )
    shutil.copyfile(base_dtb, merged_dtb)
    sz = initrd.stat().st_size
    end = load_addr + sz
    if end > 0x40000000 + (mem_mb << 20):
        raise ValueError("initrd exceeds RAM")
    subprocess.run(
        [fdtput, "-t", "u", str(merged_dtb), "/chosen", "linux,initrd-start", str(load_addr)],
        check=True,
    )
    subprocess.run(
        [fdtput, "-t", "u", str(merged_dtb), "/chosen", "linux,initrd-end", str(end)],
        check=True,
    )
