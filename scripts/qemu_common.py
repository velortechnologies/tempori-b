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
