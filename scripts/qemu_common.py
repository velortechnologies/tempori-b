"""Shared QEMU path / machine / kernel ELF helpers for Temporis stage-0 scripts."""

from __future__ import annotations

import os
import shutil
from pathlib import Path


def repo_root() -> Path:
    return Path(__file__).resolve().parents[1]


def find_qemu() -> str | None:
    env = os.environ.get("QEMU_AARCH64")
    if env:
        return env if shutil.which(env) else None
    for name in ("qemu-system-aarch64",):
        p = shutil.which(name)
        if p:
            return p
    for p in (
        "/opt/homebrew/bin/qemu-system-aarch64",
        "/usr/local/bin/qemu-system-aarch64",
    ):
        candidate = Path(p)
        if candidate.is_file() and os.access(candidate, os.X_OK):
            return str(candidate)
    return None


def kernel_elf(root: Path | None = None, *, release: bool = False) -> Path:
    r = root or repo_root()
    profile = "release" if release else "debug"
    return r / f"target/aarch64-unknown-none-softfloat/{profile}/kernel"


def qemu_machine() -> str:
    return os.environ.get("QEMU_MACHINE", "virt,gic-version=3")


def qemu_machine_usb_xhci() -> str:
    """virt + GICv3 + low PCI ECAM so the guest can program qemu-xhci BAR0.

    Default ``virt`` places ECAM at ``0x4010_0000_0000`` (outside stage-1A).
    ``highmem-ecam=off`` keeps ECAM at ``0x3f00_0000`` (see docs/usb-leases.md).
    """
    machine = qemu_machine()
    if "highmem-ecam=off" in machine or "highmem=off" in machine:
        return machine
    return f"{machine},highmem-ecam=off"
