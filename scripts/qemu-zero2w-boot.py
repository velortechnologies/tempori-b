#!/usr/bin/env python3
"""Build Tempori-B for ``RTOS_BOARD=rpi-zero2w`` and boot under QEMU ``raspi3ap``.

Produces ``target/zero2w-kernel.img`` (raw AArch64 image at 0x80000) and runs:

    qemu-system-aarch64 -M raspi3ap -nographic -kernel target/zero2w-kernel.img

Env:
  NO_BUILD=1 — skip cargo
  RTOS_KERNEL_RELEASE=1 — release profile
  QEMU_AARCH64 — qemu binary
  ZERO2W_TIMEOUT — seconds for ``probe`` (default 8); ``run`` is interactive
  USB_ATTACH=1 — attach ``usb-storage`` on ``usb-bus.0`` (optional ``USB_HUB=1``)
  USB_IMAGE / USB_RW — same as ``scripts/qemu_usb.py`` when USB_ATTACH is set

Subcommands:
  build  — cargo + objcopy only
  probe  — build, boot, require stage0 banner + Board + CurrentEL=1 + DWC2
           HPRT0
  run    — interactive QEMU (default)
  check  — refuse boot arguments that the board cannot run
  bird   — boot the userspace that ``./run-bird --zero2w`` built (``TEMPORI_INIT``,
           ``TEMPORI_BIN``) with the remaining arguments as boot arguments
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import time
from collections.abc import Sequence
from pathlib import Path

from qemu_common import find_qemu, repo_root
from qemu_zero2w import (
    build_dtb,
    build_kernel_img,
    cpu_count,
    i2c_bus_control_args,
    i2c_device_args,
    i2c_eeprom,
    profile_problem,
    run_machine,
    zero2w_qemu_argv,
)
from qemu_usb import ensure_smoke_image, smoke_image_path, zero2w_usb_device_args
from usermode1_common import write_initrd_tar

def _usb_attach() -> bool:
    return os.environ.get("USB_ATTACH", "") in ("1", "true", "yes")


def _usb_hub() -> bool:
    return os.environ.get("USB_HUB", "") in ("1", "true", "yes")


def _usb_readonly() -> bool:
    return os.environ.get("USB_RW", "") not in ("1", "true", "yes")


def qemu_cmd(
    root: Path, img: Path, *, initrd: Path | None = None, words: Sequence[str] = (), tmp: Path | None = None
) -> list[str]:
    qemu = find_qemu()
    if qemu is None:
        raise SystemExit("qemu-zero2w-boot: QEMU missing; set QEMU_AARCH64")
    extra: list[str] = []
    if _usb_attach():
        image = Path(os.environ["USB_IMAGE"]) if os.environ.get("USB_IMAGE") else smoke_image_path(root)
        ensure_smoke_image(image)
        extra = zero2w_usb_device_args(image, hub=_usb_hub(), readonly=_usb_readonly())
    tmp = tmp or Path(tempfile.mkdtemp(prefix="zero2w-dtb-"))
    if "drivers=header" in words:
        eeprom = tmp / "i2c.bin"
        eeprom.write_bytes(i2c_eeprom())
        extra += i2c_device_args(eeprom) + i2c_bus_control_args(tmp)
    # Same switches as for QEMU virt: 48 free pages, or two reserved pages at the top.
    starved = os.environ.get("TEMPORI_AS_OOM") == "1" and "user=aspace" in words
    dtb = build_dtb(
        tmp / "zero2w.dtb",
        free_pages=48 if starved else None,
        reserved_top=2 if os.environ.get("TEMPORI_TEST_RESERVE_TOP") == "1" else 0,
    )
    return zero2w_qemu_argv(img, dtb, initrd, " ".join(words), extra, qemu=qemu)


def cmd_probe(root: Path) -> int:
    import select

    img = build_kernel_img(root, smp=False)
    timeout = float(os.environ.get("ZERO2W_TIMEOUT", "8"))
    cmd = qemu_cmd(root, img)
    proc = subprocess.Popen(
        cmd,
        cwd=root,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    assert proc.stdout is not None
    fd = proc.stdout.fileno()
    out = bytearray()
    end = time.monotonic() + timeout
    want_conn = _usb_attach()
    try:
        while time.monotonic() < end:
            if select.select([fd], [], [], 0.2)[0]:
                chunk = os.read(fd, 4096)
                if not chunk:
                    break
                out.extend(chunk)
            ready = (
                b"Board: rpi-zero2w" in out
                and b"CurrentEL=1" in out
                and b"boot OK" in out
                and b"0: ready" in out
                and b"usb: dwc2 GSNPSID=" in out
                and b"HPRT0=" in out
            )
            if want_conn:
                ready = ready and b"usb: dwc2 port connected" in out
            if ready:
                break
    finally:
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=2)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=2)

    text = out.decode(errors="replace")
    need = [
        b"boot OK",
        b"Board: rpi-zero2w",
        b"CurrentEL=1",
        b"0: ready",
        b"usb: dwc2 GSNPSID=",
        b"HPRT0=",
    ]
    if want_conn:
        need.append(b"usb: dwc2 port connected")
    missing = [m.decode() for m in need if m not in out]
    if missing:
        raise SystemExit(
            "qemu-zero2w-boot probe FAILED; missing "
            + ", ".join(missing)
            + "\n--- serial ---\n"
            + text[-2500:]
        )
    if b"usermode-1: panic" in out:
        raise SystemExit("qemu-zero2w-boot probe FAILED: usermode panic\n" + text[-2500:])
    extra = " + dwc2 HPRT0"
    if want_conn:
        extra += " + port connected"
    print(f"raspi3ap rpi-zero2w: boot OK + CurrentEL=1 + ready{extra}", flush=True)
    return 0


def cmd_run(root: Path) -> int:
    img = build_kernel_img(root, smp=False)
    print(
        "Tempori-B | QEMU raspi3ap (Zero 2 W) | exit: Ctrl+A then X",
        flush=True,
    )
    return subprocess.run(qemu_cmd(root, img), cwd=root).returncode


def check_profile(words: list[str]) -> None:
    problem = profile_problem(words)
    if problem:
        raise SystemExit(f"qemu-zero2w-boot: {problem}")


def cmd_bird(root: Path, words: list[str]) -> int:
    check_profile(words)
    img = build_kernel_img(root, smp=cpu_count(words) > 1)
    with tempfile.TemporaryDirectory(prefix="zero2w-bird-") as directory:
        tmp = Path(directory)
        initrd = tmp / "initrd.tar"
        write_initrd_tar(
            str(initrd), Path(os.environ["TEMPORI_INIT"]).read_bytes(), Path(os.environ["TEMPORI_BIN"])
        )
        cmd = qemu_cmd(root, img, initrd=initrd, words=words, tmp=tmp)
        return run_machine(cmd, root, stopped=tmp if "drivers=header" in words else None)


def main() -> int:
    root = repo_root()
    action = sys.argv[1] if len(sys.argv) > 1 else "run"
    if action in ("-h", "--help", "help"):
        print(__doc__)
        return 0
    if action == "build":
        build_kernel_img(root, smp=False)
        return 0
    if action == "probe":
        return cmd_probe(root)
    if action == "run":
        return cmd_run(root)
    words = " ".join(sys.argv[2:]).split()
    if action == "check":
        check_profile(words)
        return 0
    if action == "bird":
        return cmd_bird(root, words)
    raise SystemExit(f"unknown action {action!r}; use build|probe|run|check|bird")


if __name__ == "__main__":
    raise SystemExit(main())
