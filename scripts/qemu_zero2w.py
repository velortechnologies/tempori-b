"""Shared QEMU ``raspi3ap`` boot contract for the Zero 2 W scripts.

The kernel receives a DTB in ``x0``. QEMU patches ``/chosen`` with the ``-append``
bootargs and the ``-initrd`` bounds, the same contract as QEMU ``virt``.
"""

from __future__ import annotations

import re
import subprocess
from pathlib import Path

from qemu_common import find_qemu, stop_session, stream_until

DTS = Path(__file__).resolve().parent / "dts" / "zero2w-qemu.dts"
MACHINE = "raspi3ap"
# Traces of the removed fixed-PA initrd. The serial log must never show them.
FORBIDDEN = (b"fixed initrd", b"ZERO_INITRD")


def build_dtb(out: Path, *, dma_ranges: bool = True) -> Path:
    """Compile the minimal Zero 2 W DTS. ``dma_ranges=False`` drops the ``/soc`` window."""
    text = DTS.read_text()
    if not dma_ranges:
        text = re.sub(r"^\s*dma-ranges\s*=.*\n", "", text, flags=re.M)
    src = out.with_suffix(".dts")
    src.write_text(text)
    subprocess.run(
        ["dtc", "-q", "-I", "dts", "-O", "dtb", "-o", str(out), str(src)],
        check=True,
    )
    return out


def zero2w_qemu_argv(
    kernel_img: Path,
    dtb: Path,
    initrd: Path | None,
    append: str,
    extra: list[str] | None = None,
    *,
    qemu: str | None = None,
) -> list[str]:
    """QEMU command line: raw kernel image, DTB, optional plain ustar initrd, bootargs."""
    binary = qemu or find_qemu()
    if binary is None:
        raise SystemExit("qemu-zero2w: QEMU missing; set QEMU_AARCH64")
    return [
        binary,
        "-M",
        MACHINE,
        "-nographic",
        "-kernel",
        str(kernel_img),
        "-dtb",
        str(dtb),
        *(["-initrd", str(initrd)] if initrd else []),
        "-append",
        append,
        *(extra or []),
    ]


def find_forbidden(serial: bytes) -> list[bytes]:
    """Return the forbidden fixed-initrd traces present in ``serial``."""
    return [f for f in FORBIDDEN if f in serial]


def run_serial(argv: list[str], cwd: Path, needles, timeout: float) -> tuple[bytes, list[bytes]]:
    """Run QEMU until every needle shows or ``timeout`` passes. Returns serial and missing needles."""
    proc = subprocess.Popen(
        argv,
        cwd=cwd,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        start_new_session=True,
    )
    try:
        found, data = stream_until(proc, list(needles), timeout, echo=False)
    finally:
        stop_session(proc)
    return data, [n for n in needles if not found[n]]


def check_serial(name: str, serial: bytes, missing: list[bytes]) -> None:
    """Exit with the serial tail when a needle is missing or a forbidden trace shows."""
    bad = find_forbidden(serial)
    if missing or bad:
        raise SystemExit(
            f"{name} FAILED; missing "
            + ", ".join(m.decode() for m in missing)
            + ("; forbidden " + ", ".join(b.decode() for b in bad) if bad else "")
            + "\n--- serial ---\n"
            + serial.decode(errors="replace")[-6000:]
        )
