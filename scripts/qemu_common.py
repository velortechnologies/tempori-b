"""Shared QEMU path / machine / kernel ELF helpers for Temporis stage-0 scripts."""

from __future__ import annotations

import json
import os
import re
import select
import signal
import shutil
import subprocess
import sys
import time
from pathlib import Path
from typing import NoReturn


# Kernel profiles that need two shared cores beside core 0.
THREE_CORE_USERS = frozenset(
    f"user={name}"
    for name in (
        "dynamic", "aspace", "bird", "proc", "caps", "heap", "heap-fault", "load", "contract",
        "cycle", "donate", "pi", "pi-fault", "quad", "gone",
    )
)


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


# Prompt of the Bird shell.
PROMPT = b"bsh> "


class Probe:
    """A QEMU child with a growing serial buffer and a read cursor."""

    def __init__(self, name: str, proc: subprocess.Popen, timeout: float) -> None:
        self.name = name
        self.proc = proc
        self.timeout = timeout
        self.data = bytearray()
        self.cursor = 0

    def until(self, marker: bytes, timeout: float | None = None) -> bytes:
        """Returns the bytes after the cursor up to ``marker`` and moves the cursor past it."""
        end = time.monotonic() + (self.timeout if timeout is None else timeout)
        fd = self.proc.stdout.fileno()
        while True:
            at = self.data.find(marker, self.cursor)
            if at >= 0:
                chunk = bytes(self.data[self.cursor : at])
                self.cursor = at + len(marker)
                return chunk
            left = end - time.monotonic()
            if left <= 0 or not select.select([fd], [], [], left)[0]:
                self.fail(f"timeout waiting for {marker!r}")
            chunk = os.read(fd, 4096)
            if not chunk:
                self.fail(f"QEMU ended before {marker!r}")
            sys.stdout.buffer.write(chunk)
            sys.stdout.flush()
            self.data.extend(chunk)

    def until_all(self, markers: list[bytes], timeout: float | None = None) -> bytes:
        """Waits for every marker after the cursor, in any order. Moves the cursor past the last."""
        start = self.cursor
        end = start
        for marker in markers:
            self.cursor = start
            self.until(marker, timeout)
            end = max(end, self.cursor)
        self.cursor = end
        return bytes(self.data[start:end])

    def run(self, line: bytes) -> bytes:
        """Sends a shell line and returns the output up to the next prompt."""
        self.proc.stdin.write(line + b"\n")
        self.proc.stdin.flush()
        return self.until(PROMPT)

    def fail(self, why: str) -> NoReturn:
        """Exits with ``why`` and the serial tail."""
        raise SystemExit(
            f"{self.name}: FAILED: {why}\n--- serial tail ---\n"
            + bytes(self.data[-4000:]).decode("utf-8", errors="replace")
        )


def irq_wakes(serial: bytes) -> int:
    """IRQ deliveries `usbd` reports on `usbd: irq wakes=<n>` (0 when the line is missing)."""
    m = re.search(rb"usbd: irq wakes=([0-9]+)\n", serial)
    return int(m.group(1)) if m else 0


def require_irq_wakes(name: str, serial: bytes) -> None:
    """Exit unless the controller IRQ woke `usbd` at least once."""
    if irq_wakes(serial) == 0:
        raise SystemExit(
            f"{name} FAILED; no `usbd: irq wakes=<n>` with n > 0\n--- serial ---\n"
            + serial.decode(errors="replace")[-4000:]
        )


def qemu_machine() -> str:
    return os.environ.get("QEMU_MACHINE", "virt,gic-version=3")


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
