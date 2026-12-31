"""Shared QEMU ``raspi3ap`` boot contract for the Zero 2 W scripts.

The kernel receives a DTB in ``x0``. QEMU patches ``/chosen`` with the ``-append``
bootargs and the ``-initrd`` bounds, the same contract as QEMU ``virt``.
"""

from __future__ import annotations

import io
import os
import re
import shutil
import socket
import subprocess
import tarfile
from pathlib import Path

from el0_build import TARGET, build_userspace, build_zero_init
from qemu_common import THREE_CORE_USERS, find_qemu, kernel_elf, stop_session, stream_until
from qemu_usb import Qmp

DTS = Path(__file__).resolve().parent / "dts" / "zero2w-qemu.dts"
MACHINE = "raspi3ap"
# Traces of the removed fixed-PA initrd. The serial log must never show them.
FORBIDDEN = (b"fixed initrd", b"ZERO_INITRD")

# RAM that raspi3ap leaves to the cores. The GPU keeps the top 64 MiB of the 512 MiB.
RAM_BYTES = 448 << 20
PAGE = 4096

# Register that identifies the emulated I2C device, and its value.
I2C_DEVICE, I2C_ID_REG, I2C_ID = 0x6A, 0x0F, 0x6B

# Boot words that need the VirtIO or PL011 devices of QEMU ``virt``.
VIRT_ONLY = frozenset({"user=net", "user=nettest", "user=unified", "user=drivers", "drivers=virt"})
TWO_CORE_USERS = frozenset({"user=usb", "user=preempt", "user=local"})


def cpu_count(words: list[str]) -> int:
    """Cores that the boot arguments request."""
    return next((int(w[4:]) for w in words if w.startswith("smp=")), 1)


def profile_problem(words: list[str]) -> str | None:
    """Reason why the board cannot run these boot arguments, else ``None``."""
    for word in words:
        if word in VIRT_ONLY:
            return f"{word} needs the devices of QEMU virt"
        if word.startswith("smp=") and word[4:] not in ("1", "2", "3", "4"):
            return "use smp=1..4"
    needs = 1
    if THREE_CORE_USERS.intersection(words):
        needs = 3
    elif any(w in TWO_CORE_USERS or w.startswith(("job=", "dynroot=")) for w in words):
        needs = 2
    if cpu_count(words) < needs:
        return f"use smp={needs}..4 for this profile"
    return None


def build_dtb(
    out: Path, *, dma_ranges: bool = True, free_pages: int | None = None, reserved_top: int = 0
) -> Path:
    """Compile the minimal Zero 2 W DTS.

    ``dma_ranges=False`` or ``ZERO_DTS_NO_DMA_RANGES=1`` drops the ``/soc`` window (break-check).
    ``free_pages`` reserves all RAM but the top pages, to test the kernel without free memory.
    ``reserved_top`` reserves that many top pages, to test the page accounting.
    """
    text = DTS.read_text()
    if not dma_ranges or os.environ.get("ZERO_DTS_NO_DMA_RANGES") == "1":
        text = re.sub(r"^\s*dma-ranges\s*=.*\n", "", text, flags=re.M)
    regions = []
    if free_pages is not None:
        regions.append((0, RAM_BYTES - free_pages * PAGE))
    if reserved_top:
        regions.append((RAM_BYTES - reserved_top * PAGE, reserved_top * PAGE))
    if regions:
        nodes = "".join(f"        test@{at:x} {{ reg = <{at:#x} {size:#x}>; }};\n" for at, size in regions)
        node = (
            "    reserved-memory {\n        #address-cells = <1>;\n        #size-cells = <1>;\n        ranges;\n"
            f"{nodes}    }};\n"
        )
        text = text.replace("    chosen { };\n", "    chosen { };\n" + node)
    src = out.with_suffix(".dts")
    src.write_text(text)
    subprocess.run(
        ["dtc", "-q", "-I", "dts", "-O", "dtb", "-o", str(out), str(src)],
        check=True,
    )
    return out


def i2c_eeprom() -> bytes:
    """Registers of the emulated I2C device: each holds its own number, but the ID register.

    QEMU rounds a drive up to 512 bytes and keeps bit 8 of the address between transfers. The device
    has 8-bit registers, so the upper half mirrors them.
    """
    data = bytearray(range(256))
    data[I2C_ID_REG] = I2C_ID
    return bytes(data) * 2


def i2c_device_args(eeprom: Path) -> list[str]:
    """QEMU arguments for a device on I2C1."""
    return [
        "-drive", f"if=none,id=i2c-rom,format=raw,file={eeprom}",
        "-device", f"at24c-eeprom,bus=i2c-bus.1,address={I2C_DEVICE:#x},rom-size=512,address-size=1,drive=i2c-rom",
    ]


def i2c_bus_control_args(directory: Path) -> list[str]:
    """QEMU arguments that stop the cores at reset until :func:`release_with_pull_ups`."""
    return [
        "-S",
        "-qmp", f"unix:{directory / 'qmp.sock'},server=on,wait=off",
        "-qtest", f"unix:{directory / 'qtest.sock'},server=on,wait=off",
        "-qtest-log", "none",
    ]


def set_i2c_pull_ups(qtest: socket.socket) -> None:
    """Sets the levels of GPIO 2 and 3 high, as the pull-ups of an idle bus do.

    ``raspi3ap`` models the levels but no pull-ups. The reset clears them, so set them after it.
    """
    gpset0 = 0x3F20001C
    qtest.sendall(f"writel {gpset0:#x} 0xc\n".encode())
    reply = qtest.makefile("r").readline().strip()
    if reply != "OK":
        raise SystemExit(f"qemu-zero2w: QEMU refused the I2C pull-ups: {reply}")


def release_with_pull_ups(directory: Path) -> None:
    """Sets the bus levels of a machine that :func:`i2c_bus_control_args` stopped, then runs it."""
    qmp = Qmp(directory / "qmp.sock")
    with socket.socket(socket.AF_UNIX) as qtest:
        qtest.settimeout(5)
        qtest.connect(str(directory / "qtest.sock"))
        set_i2c_pull_ups(qtest)
    qmp.execute("cont")


def run_machine(cmd: list[str], cwd: Path, *, stopped: Path | None = None) -> int:
    """Runs QEMU on this terminal until it ends.

    ``stopped`` is the directory of :func:`i2c_bus_control_args` when they are part of ``cmd``.
    """
    with subprocess.Popen(cmd, cwd=cwd) as qemu:
        try:
            if stopped:
                release_with_pull_ups(stopped)
        except BaseException:
            # The paused machine never ends by itself.
            qemu.kill()
            raise
        return qemu.wait()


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


def find_objcopy() -> str:
    env = os.environ.get("OBJCOPY")
    if env and shutil.which(env):
        return env
    sysroot = subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip()
    for p in Path(sysroot).joinpath("lib/rustlib").rglob("llvm-objcopy"):
        if p.is_file() and os.access(p, os.X_OK):
            return str(p)
    for name in ("rust-objcopy", "llvm-objcopy", "aarch64-linux-gnu-objcopy"):
        found = shutil.which(name)
        if found:
            return found
    raise SystemExit("qemu-zero2w: no objcopy (set OBJCOPY=… or install llvm-tools)")


def build_kernel_img(root: Path, *, smp: bool = True) -> Path:
    """Builds the Zero 2 W kernel and its raw image. ``NO_BUILD=1`` skips cargo."""
    release = os.environ.get("RTOS_KERNEL_RELEASE") == "1"
    if os.environ.get("NO_BUILD") != "1":
        cmd = ["cargo", "build", "-p", "kernel", "--target", TARGET]
        if smp:
            cmd += ["--features", "smp"]
        if release:
            cmd.append("--release")
        subprocess.run(cmd, cwd=root, check=True, env=dict(os.environ, RTOS_BOARD="rpi-zero2w"))
    elf = kernel_elf(root, release=release)
    if not elf.is_file():
        raise SystemExit(f"qemu-zero2w: missing ELF {elf}")
    out = root / "target" / "zero2w-kernel.img"
    out.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run([find_objcopy(), "--strip-all", "-O", "binary", str(elf), str(out)], check=True)
    print(f"image: {out} ({out.stat().st_size} bytes)", flush=True)
    return out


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
