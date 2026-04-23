#!/usr/bin/env python3
"""RT-3a: three Pi 5 release flashes + serial captures for ``mode=test-irq-latency``.

Appends each raw capture (stdout from ``pi5-full-rite.py``) to ``docs/pi5-irq-latency.md``,
and writes ``artifacts/rt3a-tabularium-mirror.md`` (gitignored) — one file to copy into
Tabularium ``rtos/meetings/rt-3a-latency`` via ``say_document`` / ``append_document``.

Requires the same acknowledgments as ``pi5-full-rite`` (``PI5_HOST``, flash ack, optional
``PI5_REMOTE_OBJCOPY``). Sets ``PI5_CMDLINE_MINIMAL_BARE_METAL=1`` (drop Linux ``rdinit=`` cruft),
``PI5_MIRROR_STANDARD_KERNELS=1`` (same image to ``kernel8.img`` + ``kernel_2712.img``). Default:
release kernel (``PI5_RELEASE=1`` and ``RTOS_KERNEL_RELEASE=1``).
"""

from __future__ import annotations

import datetime as _dt
import os
import subprocess
import sys
from pathlib import Path

from qemu_common import repo_root


def _git_head(root: Path) -> str:
    r = subprocess.run(
        ["git", "-C", str(root), "rev-parse", "HEAD"],
        capture_output=True,
        text=True,
        check=False,
    )
    return (r.stdout or "").strip() or "(git rev-parse failed)"


def _flash_ok() -> bool:
    return os.environ.get("PI5_I_WILL_FLASH_SDA") == "1" or os.environ.get(
        "PI5_AUTOMATED_RITE"
    ) == "1"


def main() -> int:
    root = repo_root()
    host = os.environ.get("PI5_HOST", "").strip()
    if not host:
        print(
            "pi5-irq-latency-evidence: PI5_HOST is required (lab management host)",
            file=sys.stderr,
        )
        return 1
    if not _flash_ok():
        print(
            "pi5-irq-latency-evidence: set PI5_I_WILL_FLASH_SDA=1 or PI5_AUTOMATED_RITE=1 "
            "(same destructive scope as pi5-full-rite)",
            file=sys.stderr,
        )
        return 1

    ledger = root / "docs" / "pi5-irq-latency.md"
    script = root / "scripts" / "pi5-full-rite.py"
    head = _git_head(root)
    stamp = _dt.datetime.now(tz=_dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")

    env = os.environ.copy()
    env["PI5_CMDLINE_MODE"] = "test-irq-latency"
    env["PI5_CMDLINE_MINIMAL_BARE_METAL"] = "1"
    env["PI5_MIRROR_STANDARD_KERNELS"] = "1"
    env["PI5_EXPECT_TEST_IRQ_LATENCY"] = "1"
    env["PI5_RELEASE"] = env.get("PI5_RELEASE", "1")
    env["RTOS_KERNEL_RELEASE"] = env.get("RTOS_KERNEL_RELEASE", "1")
    if not env.get("PI5_SMOKE_TIMEOUT"):
        env["PI5_SMOKE_TIMEOUT"] = "120"
    env.setdefault("PI5_DEVBOARD_RESET", "1")

    mirror_chunks: list[str] = []
    for run in (1, 2, 3):
        print(f"pi5-irq-latency-evidence: run {run}/3 …", file=sys.stderr)
        r = subprocess.run(
            [sys.executable, str(script)],
            cwd=root,
            env=env,
            capture_output=True,
            text=True,
        )
        block = (r.stdout or "") + (r.stderr or "")
        if r.returncode != 0:
            print(
                f"pi5-irq-latency-evidence: pi5-full-rite failed (exit {r.returncode})",
                file=sys.stderr,
            )
            if block.strip():
                print(block[-8000:], file=sys.stderr)
            return r.returncode or 1

        meta = (
            f"- kernel tree HEAD: `{head}`\n"
            f"- idle-timer condition, up to 512 samples; budget per meeting rt-3a-latency\n\n"
            if run == 1
            else ""
        )
        append = (
            f"### Pi 5 run {run}/3 — {stamp} (UTC)\n\n"
            f"{meta}"
            "```text\n"
            f"{block.rstrip()}\n"
            "```\n\n"
        )
        ledger.write_text(ledger.read_text(encoding="utf-8") + append, encoding="utf-8")
        mirror_chunks.append(append)
        print(f"pi5-irq-latency-evidence: run {run} appended to {ledger}", file=sys.stderr)

    mirror_dir = root / "artifacts"
    mirror_dir.mkdir(parents=True, exist_ok=True)
    mirror_path = mirror_dir / "rt3a-tabularium-mirror.md"
    mirror_header = (
        "# RT-3a — Tabularium paste bundle (machine-generated)\n\n"
        "Pi 5 serial evidence (three boots). Copy from the line after `---` into Tabularium "
        "`rtos/meetings/rt-3a-latency` (e.g. `say_document` from **Cogis** or `append_document` "
        "for raw continuation).\n\n"
        "---\n\n"
    )
    mirror_path.write_text(mirror_header + "".join(mirror_chunks), encoding="utf-8")
    print(f"pi5-irq-latency-evidence: Tabularium mirror bundle → {mirror_path}", file=sys.stderr)

    print(
        "pi5-irq-latency-evidence: ok — paste the three ```text blocks (or full appended section) "
        "into Tabularium rtos/meetings/rt-3a-latency for the meeting scroll.",
        file=sys.stderr,
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
