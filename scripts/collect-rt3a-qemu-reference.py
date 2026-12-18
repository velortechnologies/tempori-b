#!/usr/bin/env python3
"""Collect three QEMU ``mode=test-irq-latency`` serial captures for **docs only**.

**Not** Raspberry Pi 5 RT-3a authority — meeting doctrine: Pi silicon is the reliquary.
This script exists so CI / dev laptops can refresh **comparison** artifacts under ``docs/``
when Enginseer requests artifact collection without lab wire.
"""

from __future__ import annotations

import datetime as _dt
import os
import subprocess
import sys
import tempfile
from pathlib import Path

from qemu_common import find_qemu, kernel_elf, qemu_machine, repo_root


def _run_capture(qemu: str, kernel: Path, machine: str, timeout: float, append: str) -> str:
    with tempfile.NamedTemporaryFile(prefix="rtos-serial-", delete=False) as f:
        serial_path = f.name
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
        "-append",
        append,
    ]
    try:
        subprocess.run(cmd, check=False, timeout=timeout)
    except subprocess.TimeoutExpired:
        pass
    data = Path(serial_path).read_bytes()
    Path(serial_path).unlink(missing_ok=True)
    return data.decode("utf-8", errors="replace")


def _git_head(root: Path) -> str:
    r = subprocess.run(
        ["git", "-C", str(root), "rev-parse", "HEAD"],
        capture_output=True,
        text=True,
        check=False,
    )
    return (r.stdout or "").strip() or "(unknown)"


def main() -> int:
    root = repo_root()
    qemu = find_qemu()
    if qemu is None:
        print("collect-rt3a-qemu-reference: QEMU missing", file=sys.stderr)
        return 1
    use_release = os.environ.get("QEMU_SMOKE_DEBUG_KERNEL", "").strip() != "1"
    elf = kernel_elf(root, release=use_release)
    if not elf.is_file():
        print(f"collect-rt3a-qemu-reference: build kernel first: {elf}", file=sys.stderr)
        return 1
    subprocess.run(
        [
            "cargo",
            "build",
            "-p",
            "kernel",
            "--target",
            "aarch64-unknown-none-softfloat",
        ]
        + (["--release"] if use_release else []),
        cwd=root,
        check=True,
    )
    if not elf.is_file():
        print(f"collect-rt3a-qemu-reference: ELF still missing: {elf}", file=sys.stderr)
        return 1

    machine = qemu_machine()
    timeout = float(os.environ.get("QEMU_SMOKE_TIMEOUT", "12"))
    timeout = max(timeout, 45.0)
    stamp = _dt.datetime.now(tz=_dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    head = _git_head(root)
    profile = "release" if use_release else "debug"

    chunks: list[str] = []
    for run in (1, 2, 3):
        print(f"collect-rt3a-qemu-reference: QEMU run {run}/3 …", file=sys.stderr)
        text = _run_capture(qemu, elf, machine, timeout, "mode=test-irq-latency")
        need = (
            "irq-latency: VERDICT=COMPLETE",
            "irq-latency: samples=",
            "irq-latency: delivery_ticks",
            "irq-latency: wake_to_thread_ticks",
        )
        for n in need:
            if n not in text:
                print(
                    f"collect-rt3a-qemu-reference: run {run} missing marker {n!r}",
                    file=sys.stderr,
                )
                return 1
        chunks.append(
            f"### QEMU run {run}/3 — {stamp} (UTC)\n\n"
            "```text\n"
            f"{text.rstrip()}\n"
            "```\n\n"
        )

    (root / "artifacts").mkdir(exist_ok=True)
    out = root / "artifacts" / "rt3a-irq-latency-qemu-reference-runs.md"
    header = (
        "# RT-3a — QEMU reference captures (`mode=test-irq-latency`)\n\n"
        "**Not Pi 5 evidence.** Authoritative IRQ latency numbers "
        "come from **Raspberry Pi 5** serial (`Board: rpi5`, `SAMPLE_CAP=512`). This file is "
        "three successive **QEMU `virt`** boots for harness / CI comparison only (`SAMPLE_CAP=64` "
        "on `qemu_virt`).\n\n"
        f"- collected_at: `{stamp}`\n"
        f"- kernel git: `{head}`\n"
        f"- ELF profile: `{profile}`\n"
        f"- QEMU: `{qemu}`\n"
        f"- machine: `{machine}`\n\n"
        "---\n\n"
    )
    out.write_text(header + "".join(chunks), encoding="utf-8")
    print(f"collect-rt3a-qemu-reference: wrote {out}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
