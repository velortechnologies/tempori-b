"""Shared QEMU path / machine / kernel ELF helpers for Temporis stage-0 scripts."""

from __future__ import annotations

import json
import os
import select
import signal
import shutil
import subprocess
import sys
import time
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


def cargo_target_dir(root: Path) -> Path:
    """Cargo's real target dir (honors ``CARGO_TARGET_DIR`` and config)."""
    out = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--no-deps"],
        cwd=root,
        check=True,
        capture_output=True,
        text=True,
        timeout=60,
    ).stdout
    return Path(json.loads(out)["target_directory"])


def kernel_elf(root: Path | None = None, *, release: bool = False) -> Path:
    r = root or repo_root()
    profile = "release" if release else "debug"
    return cargo_target_dir(r) / "aarch64-unknown-none-softfloat" / profile / "kernel"


def stream_until(proc, needles, timeout, *, echo=True):
    """Read ``proc.stdout`` until every needle is seen or ``timeout`` passes.

    Never blocks past the deadline, even on a partial line. Returns which
    needles were seen and the captured bytes.
    """
    found = {n: False for n in needles}
    data = bytearray()
    end = time.monotonic() + timeout
    fd = proc.stdout.fileno()
    while not all(found.values()):
        left = end - time.monotonic()
        if left <= 0:
            break
        ready, _, _ = select.select([fd], [], [], left)
        if not ready:
            break
        chunk = os.read(fd, 4096)
        if not chunk:
            break
        if echo:
            sys.stdout.buffer.write(chunk)
            sys.stdout.flush()
        data.extend(chunk)
        for n in needles:
            found[n] = found[n] or n in data
    return found, bytes(data)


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


def stop_session(proc, *, quit_serial: bool = False) -> None:
    """Stop a child started with ``start_new_session=True`` and its whole group.

    With ``quit_serial`` send QEMU's ``Ctrl-A x`` first so it exits cleanly.
    """
    if quit_serial and proc.stdin is not None:
        try:
            proc.stdin.write(b"\x01x")
            proc.stdin.flush()
        except OSError:
            pass
    try:
        proc.wait(timeout=5)
    except subprocess.TimeoutExpired:
        pass
    try:
        os.killpg(proc.pid, signal.SIGKILL)
    except (ProcessLookupError, PermissionError):
        pass
    proc.wait(timeout=5)
