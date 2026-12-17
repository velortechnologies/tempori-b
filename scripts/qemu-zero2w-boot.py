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
           HPRT0 + lease catalogue mediated GSNPSID
  run    — interactive QEMU (default)
"""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from qemu_common import find_qemu, kernel_elf, repo_root
from qemu_zero2w import build_dtb, zero2w_qemu_argv
from qemu_usb import ensure_smoke_image, smoke_image_path, zero2w_usb_device_args

BOARD = "rpi-zero2w"
IMG_NAME = "zero2w-kernel.img"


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
    raise SystemExit("qemu-zero2w-boot: no objcopy (set OBJCOPY=… or install llvm-tools)")


def elf_path(root: Path, *, release: bool) -> Path:
    return kernel_elf(root, release=release)


def img_path(root: Path) -> Path:
    return root / "target" / IMG_NAME


def build(root: Path) -> Path:
    release = os.environ.get("RTOS_KERNEL_RELEASE") == "1"
    if os.environ.get("NO_BUILD") != "1":
        cmd = [
            "cargo",
            "build",
            "-p",
            "kernel",
            "--target",
            "aarch64-unknown-none-softfloat",
        ]
        if release:
            cmd.append("--release")
        env = dict(os.environ, RTOS_BOARD=BOARD)
        subprocess.run(cmd, cwd=root, check=True, env=env)

    elf = elf_path(root, release=release)
    if not elf.is_file():
        raise SystemExit(f"qemu-zero2w-boot: missing ELF {elf}")

    out = img_path(root)
    out.parent.mkdir(parents=True, exist_ok=True)
    objcopy = find_objcopy()
    subprocess.run(
        [objcopy, "--strip-all", "-O", "binary", str(elf), str(out)],
        check=True,
    )
    print(f"image: {out} ({out.stat().st_size} bytes)", flush=True)
    return out


def _usb_attach() -> bool:
    return os.environ.get("USB_ATTACH", "") in ("1", "true", "yes")


def _usb_hub() -> bool:
    return os.environ.get("USB_HUB", "") in ("1", "true", "yes")


def _usb_readonly() -> bool:
    return os.environ.get("USB_RW", "") not in ("1", "true", "yes")


def qemu_cmd(root: Path, img: Path) -> list[str]:
    qemu = find_qemu()
    if qemu is None:
        raise SystemExit("qemu-zero2w-boot: QEMU missing; set QEMU_AARCH64")
    extra: list[str] = []
    if _usb_attach():
        image = Path(os.environ["USB_IMAGE"]) if os.environ.get("USB_IMAGE") else smoke_image_path(root)
        ensure_smoke_image(image)
        extra = zero2w_usb_device_args(image, hub=_usb_hub(), readonly=_usb_readonly())
    dtb = build_dtb(Path(tempfile.mkdtemp(prefix="zero2w-dtb-")) / "zero2w.dtb")
    return zero2w_qemu_argv(img, dtb, None, "", extra, qemu=qemu)


def cmd_probe(root: Path) -> int:
    import select

    img = build(root)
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
                and b"usb: lease backend=Dwc2" in out
                and b"mmio_live=1" in out
                and b"usb: lease GSNPSID=" in out
                and b"(mediated)" in out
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
        b"usb: lease backend=Dwc2",
        b"mmio_live=1",
        b"usb: lease GSNPSID=",
        b"(mediated)",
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
    extra = " + dwc2 HPRT0 + lease mediated GSNPSID"
    if want_conn:
        extra += " + port connected"
    print(f"raspi3ap rpi-zero2w: boot OK + CurrentEL=1 + ready{extra}", flush=True)
    return 0


def cmd_run(root: Path) -> int:
    img = build(root)
    print(
        "Tempori-B | QEMU raspi3ap (Zero 2 W) | exit: Ctrl+A then X",
        flush=True,
    )
    return subprocess.run(qemu_cmd(root, img), cwd=root).returncode


def main() -> int:
    root = repo_root()
    action = sys.argv[1] if len(sys.argv) > 1 else "run"
    if action in ("-h", "--help", "help"):
        print(__doc__)
        return 0
    if action == "build":
        build(root)
        return 0
    if action == "probe":
        return cmd_probe(root)
    if action == "run":
        return cmd_run(root)
    raise SystemExit(f"unknown action {action!r}; use build|probe|run")


if __name__ == "__main__":
    raise SystemExit(main())
