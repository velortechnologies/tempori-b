"""Shared QEMU ``raspi3ap`` boot contract for the Zero 2 W scripts.

The kernel receives a DTB in ``x0``. QEMU patches ``/chosen`` with the ``-append``
bootargs and the ``-initrd`` bounds, the same contract as QEMU ``virt``.
"""

from __future__ import annotations

import io
import os
import re
import subprocess
import sys
import tarfile
from pathlib import Path

from el0_build import TARGET, build_userspace, build_zero_init
from qemu_common import find_qemu, stop_session, stream_until

DTS = Path(__file__).resolve().parent / "dts" / "zero2w-qemu.dts"
MACHINE = "raspi3ap"
# Traces of the removed fixed-PA initrd. The serial log must never show them.
FORBIDDEN = (b"fixed initrd", b"ZERO_INITRD")


def build_dtb(out: Path, *, dma_ranges: bool = True) -> Path:
    """Compile the minimal Zero 2 W DTS.

    ``dma_ranges=False`` or ``ZERO_DTS_NO_DMA_RANGES=1`` drops the ``/soc`` window (break-check).
    """
    text = DTS.read_text()
    if not dma_ranges or os.environ.get("ZERO_DTS_NO_DMA_RANGES") == "1":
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


def build_kernel_img(root: Path) -> Path:
    """Builds the Zero 2 W kernel and its raw image."""
    cmd = ["cargo", "build", "-p", "kernel", "--target", TARGET, "--features", "smp"]
    if os.environ.get("RTOS_KERNEL_RELEASE") == "1":
        cmd.append("--release")
    env = dict(os.environ, RTOS_BOARD="rpi-zero2w")
    subprocess.run(cmd, cwd=root, check=True, env=env)
    subprocess.run(
        [sys.executable, str(root / "scripts/qemu-zero2w-boot.py"), "build"],
        cwd=root,
        check=True,
        env=dict(env, NO_BUILD="1"),
    )
    img = root / "target" / "zero2w-kernel.img"
    if not img.is_file():
        raise SystemExit(f"qemu-zero2w: missing {img}")
    return img


def build_usb_initrd(root: Path, out: Path, *, cfgs: dict[str, str] | None = None) -> Path:
    """Builds the USB services into ``out`` and packs them into an initrd."""
    apps = ["usbinit", "usbd", "blkread"]
    build_userspace(root, out, apps, warnings_as_errors=set(apps), cfgs=cfgs)
    build_zero_init(root, out)
    initrd = out / "initrd.tar"
    with tarfile.open(initrd, mode="w:", format=tarfile.USTAR_FORMAT) as tf:
        for name in ("bin/", "sbin/"):
            folder = tarfile.TarInfo(name)
            folder.type = tarfile.DIRTYPE
            folder.mode = 0o755
            tf.addfile(folder)
        for name in ("init", *apps):
            data = (out / name).read_bytes()
            item = tarfile.TarInfo(f"sbin/{name}")
            item.mode = 0o755
            item.size = len(data)
            tf.addfile(item, io.BytesIO(data))
    return initrd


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


_CHANNEL_WRITE = re.compile(
    r"^usb_dwc2_hreg1_write\s+\S+\s+(HCCHAR|HCTSIZ)\s*(\d+) val 0x([0-9a-f]+) old 0x([0-9a-f]+)",
    re.MULTILINE,
)


# A write to HPRT0 with the port reset bit.
_PORT_RESET = re.compile(r"^usb_dwc2_hreg0_write\s+\S+\s+HPRT0\s+val 0x([0-9a-f]+)")
PORT_RESET_BIT = 1 << 8


def toggle_trace_args(path: Path) -> list[str]:
    """QEMU arguments that log the port and channel registers for :func:`toggle_problem`."""
    events = ("usb_dwc2_hreg0_write", "usb_dwc2_hreg1_write")
    return [arg for e in events for arg in ("-trace", f"enable={e}")] + ["-D", str(path)]


class _ToggleReplay:
    """Follows the bulk transfers of a register trace and the DATA0/DATA1 PID that each needs.

    The toggle advances once per packet, so a transfer with an even packet count keeps it. A port
    reset restarts it at DATA0. The replay does not model the toggle reset after a cleared halt.
    """

    def __init__(self, trace: str) -> None:
        # (endpoint, 1 for IN) -> bit of the next PID
        self.expected: dict[tuple[int, int], int] = {}
        # channel -> endpoint of the last transfer. It counts once the channel is programmed again.
        self.running: dict[str, tuple[int, int]] = {}
        self.even = 0
        self.problem: str | None = None
        self._programmed: dict[str, int] = {}  # channel -> last HCTSIZ
        for line in trace.splitlines():
            self._feed(line)
            if self.problem:
                break

    def _feed(self, line: str) -> None:
        reset = _PORT_RESET.match(line)
        if reset and int(reset[1], 16) & PORT_RESET_BIT:
            self.running.clear()
            self.expected.clear()
        write = _CHANNEL_WRITE.match(line)
        if write is None:
            return
        name, channel, val, old = write.groups()
        value = int(val, 16)
        if name == "HCTSIZ":
            endpoint = self.running.pop(channel, None)
            if endpoint is not None:
                # The core counts PKTCNT down, so `old` holds the packets that did not move.
                packets = (self._programmed[channel] >> 19 & 0x3FF) - (int(old, 16) >> 19 & 0x3FF)
                self.expected[endpoint] = self.expected.get(endpoint, 0) ^ packets & 1
                self.even += packets > 0 and packets % 2 == 0
            self._programmed[channel] = value
            return
        enabled, disabled, bulk = value >> 31 & 1, value >> 30 & 1, (value >> 18 & 3) == 2
        if not enabled or disabled or not bulk or channel not in self._programmed:
            return
        endpoint = (value >> 11 & 0xF, value >> 15 & 1)
        pid = self._programmed[channel] >> 30 & 1
        want = self.expected.get(endpoint, 0)
        if pid != want:
            way = "IN" if endpoint[1] else "OUT"
            self.problem = f"bulk {way} endpoint {endpoint[0]}: sent DATA{pid}, expected DATA{want}"
        self.running[channel] = endpoint


def toggle_problem(trace: str) -> str | None:
    """Check the DATA0/DATA1 PID of every bulk transfer. ``None`` when the sequence is right.

    QEMU accepts any PID, but a real device drops a packet with the wrong one. Use the check for
    runs without a stall.
    """
    replay = _ToggleReplay(trace)
    if replay.problem:
        return replay.problem
    if not replay.even:
        return "no bulk transfer with an even packet count in the trace"
    return None


def next_out_toggle(trace: str) -> int | None:
    """PID bit of the next bulk OUT packet. ``None`` before the first one or while one runs."""
    replay = _ToggleReplay(trace)
    if any(not way for _, way in replay.running.values()):
        return None
    return next((bit for (_, way), bit in replay.expected.items() if not way), None)


DMA_BREAK_MARKER = "usb: no dma-ranges"


def dma_break_verdict(returncode: int, output: str) -> str | None:
    """``None`` when the no-``dma-ranges`` run failed for the right reason, else the problem."""
    if returncode == 0:
        return "zero-dma-break: BOT passed without dma-ranges (oracle is broken)"
    if DMA_BREAK_MARKER not in output:
        return f"zero-dma-break: failed, but the log has no `{DMA_BREAK_MARKER}`"
    return None
