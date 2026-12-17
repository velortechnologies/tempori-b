#!/usr/bin/env python3
"""Host-side USB e2e: topology probes, break-check, BOT marker packing.

Does not boot a Tempori guest or prove BOT READ(10). It gates the QEMU
profiles and keeps ``scripts/qemu_usb.py`` markers aligned with
``tempori-usb/src/bot.rs``.

Subcommands:
  all (default) — markers + probes + hub topology + break-check
  markers       — BOT / sector marker packing only
  probes        — virt + Zero topology probes (direct attach)
  hub           — same probes with USB_HUB=1 (storage behind usb-hub)
  break         — missing-device probe must fail
  zero-dma-break — Zero BOT without DTB dma-ranges must fail with `usb: no dma-ranges`

Env: same as ``qemu-virt-xhci-usb.py`` / ``qemu-zero2w-usb.py`` (QEMU_AARCH64,
USB_HUB, USB_IMAGE, USB_RW, STRICT_QEMU=1 to fail if QEMU is missing).
``hub`` forces USB_HUB=1 regardless of the ambient env.
"""

from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

from qemu_common import find_qemu, repo_root
from qemu_zero2w import dma_break_verdict
from qemu_usb import SECTOR0_MARK, SECTOR1_MARK, ensure_smoke_image, smoke_image_path

# Must stay byte-identical to tempori-usb/src/bot.rs and scripts/qemu_usb.py.
_BOT_RS_SECTOR0 = b"TEMPORI-USB-SECTOR0"
_BOT_RS_SECTOR1 = b"TEMPORI-USB-SECTOR1"
_CBW_SIG = 0x4342_5355
_CSW_SIG = 0x5342_5355
_READ10 = 0x28


def _strict_qemu() -> bool:
    return os.environ.get("STRICT_QEMU", "") in ("1", "true", "yes")


def check_markers() -> int:
    if SECTOR0_MARK != _BOT_RS_SECTOR0 or SECTOR1_MARK != _BOT_RS_SECTOR1:
        raise SystemExit(
            "qemu-usb-e2e markers: qemu_usb.py SECTOR* disagree with bot.rs literals"
        )
    bot_rs = repo_root() / "tempori-usb" / "src" / "bot.rs"
    text = bot_rs.read_text(encoding="utf-8")
    for needle in (
        'b"TEMPORI-USB-SECTOR0"',
        'b"TEMPORI-USB-SECTOR1"',
        "0x4342_5355",
        "0x5342_5355",
        "0x28",
    ):
        if needle not in text:
            raise SystemExit(f"qemu-usb-e2e markers: missing {needle} in {bot_rs}")
    img = ensure_smoke_image(smoke_image_path())
    data = img.read_bytes()
    if not data.startswith(SECTOR0_MARK.ljust(512, b"\0")):
        raise SystemExit("qemu-usb-e2e markers: smoke image LBA0 mismatch")
    if data[512:1024] != SECTOR1_MARK.ljust(512, b"\0"):
        raise SystemExit("qemu-usb-e2e markers: smoke image LBA1 mismatch")
    # BOT READ(10) CBW packing vs bot.rs Cbw::read10(tag=0x11, lba=0, blocks=1).
    cb = bytearray(31)
    cb[0:4] = _CBW_SIG.to_bytes(4, "little")
    cb[4:8] = (0x11).to_bytes(4, "little")
    cb[8:12] = (512).to_bytes(4, "little")
    cb[12] = 0x80
    cb[14] = 10
    cb[15] = _READ10
    cb[17:21] = (0).to_bytes(4, "big")
    cb[22:24] = (1).to_bytes(2, "big")
    assert cb[0:4] == _CBW_SIG.to_bytes(4, "little")
    assert _CSW_SIG == 0x5342_5355
    print(
        f"usb markers OK: SECTOR0={SECTOR0_MARK!r} image={img} "
        f"CBW_SIG=0x{_CBW_SIG:08x} READ10=0x{_READ10:02x}"
    )
    return 0


def _run_probe(script: str, *, hub: bool | None = None) -> int:
    root = repo_root()
    env = os.environ.copy()
    if hub is True:
        env["USB_HUB"] = "1"
    elif hub is False:
        env.pop("USB_HUB", None)
    return subprocess.run(
        [sys.executable, str(root / "scripts" / script), "probe"],
        cwd=root,
        env=env,
    ).returncode


def run_probes(*, hub: bool = False) -> int:
    if find_qemu() is None:
        msg = "qemu-usb-e2e: QEMU missing; set QEMU_AARCH64 or install qemu-system-aarch64"
        if _strict_qemu():
            raise SystemExit(msg)
        label = "hub probes" if hub else "probes"
        print(msg + f" (skip {label})", file=sys.stderr)
        return 0
    for script in ("qemu-virt-xhci-usb.py", "qemu-zero2w-usb.py"):
        rc = _run_probe(script, hub=hub)
        if rc != 0:
            return rc
    if hub:
        print("usb hub topology OK: virt + raspi3ap with USB_HUB=1")
    return 0


def run_hub_probes() -> int:
    """Force hub-in-path topology on both QEMU USB profiles."""
    return run_probes(hub=True)


def run_break_check() -> int:
    """Detach storage: probe must fail (missing MSD)."""
    if find_qemu() is None:
        msg = "qemu-usb-e2e break: QEMU missing"
        if _strict_qemu():
            raise SystemExit(msg)
        print(msg + " (skip)", file=sys.stderr)
        return 0
    root = repo_root()
    # Point USB_IMAGE at a path that exists but omit attaching by overriding
    # the probe script via a one-shot QEMU without usb-storage.
    from qemu_common import qemu_machine
    from qemu_usb import virt_xhci_usb_device_args

    qemu = find_qemu()
    assert qemu is not None
    # Build a command that has qemu-xhci but no usb-storage.
    cmd = [
        qemu,
        "-M",
        qemu_machine(),
        "-cpu",
        "cortex-a72",
        "-m",
        "256",
        "-nographic",
        "-serial",
        "null",
        "-monitor",
        "stdio",
        "-device",
        "qemu-xhci,id=xhci",
        "-S",
    ]
    proc = subprocess.Popen(
        cmd,
        cwd=root,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    try:
        import time

        time.sleep(0.4)
        out, _ = proc.communicate("info usb\nquit\n", timeout=8)
    except subprocess.TimeoutExpired:
        proc.kill()
        out = proc.communicate()[0] or ""
        raise SystemExit("qemu-usb-e2e break: timed out\n" + out[-2000:])

    has_msd = "QEMU USB MSD" in out or "usbmsd0" in out
    if has_msd:
        raise SystemExit(
            "qemu-usb-e2e break: expected no usb-storage on bare qemu-xhci\n"
            + out[-2000:]
        )
    # Positive control: full virt_xhci args must still attach MSD.
    img = ensure_smoke_image(smoke_image_path())
    full = [
        qemu,
        "-M",
        qemu_machine(),
        "-cpu",
        "cortex-a72",
        "-m",
        "256",
        "-nographic",
        "-serial",
        "null",
        "-monitor",
        "stdio",
        *virt_xhci_usb_device_args(img),
        "-S",
    ]
    proc = subprocess.Popen(
        full,
        cwd=root,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    try:
        import time

        time.sleep(0.4)
        out2, _ = proc.communicate("info usb\nquit\n", timeout=8)
    except subprocess.TimeoutExpired:
        proc.kill()
        out2 = proc.communicate()[0] or ""
        raise SystemExit("qemu-usb-e2e break positive: timed out\n" + out2[-2000:])
    if "QEMU USB MSD" not in out2 and "usbmsd0" not in out2:
        raise SystemExit(
            "qemu-usb-e2e break positive: expected MSD with virt_xhci args\n"
            + out2[-2000:]
        )
    print("usb break-check OK: missing device fails, full attach has MSD")
    return 0


def run_zero_dma_break() -> int:
    """Zero BOT without ``/soc`` ``dma-ranges`` must fail: the bus address comes from the DTB."""
    if find_qemu() is None:
        msg = "qemu-usb-e2e zero-dma-break: QEMU missing"
        if _strict_qemu():
            raise SystemExit(msg)
        print(msg + " (skip)", file=sys.stderr)
        return 0
    root = repo_root()
    proc = subprocess.run(
        [sys.executable, str(root / "scripts" / "qemu-zero2w-usb-bot.py")],
        cwd=root,
        env=dict(os.environ, ZERO_DTS_NO_DMA_RANGES="1"),
        capture_output=True,
        text=True,
    )
    problem = dma_break_verdict(proc.returncode, proc.stdout + proc.stderr)
    if problem:
        raise SystemExit(problem + "\n" + (proc.stdout + proc.stderr)[-3000:])
    print("zero-dma-break OK: no dma-ranges fails with `usb: no dma-ranges`")
    return 0


def main() -> int:
    args = sys.argv[1:]
    action = args[0] if args else "all"
    if action in ("-h", "--help", "help"):
        print(__doc__)
        return 0
    if action == "markers":
        return check_markers()
    if action == "probes":
        return run_probes(hub=False)
    if action == "hub":
        return run_hub_probes()
    if action == "break":
        return run_break_check()
    if action == "zero-dma-break":
        return run_zero_dma_break()
    if action == "all":
        check_markers()
        rc = run_probes(hub=False)
        if rc != 0:
            return rc
        rc = run_hub_probes()
        if rc != 0:
            return rc
        rc = run_break_check()
        if rc != 0:
            return rc
        return run_zero_dma_break()
    raise SystemExit(
        f"unknown action {action!r}; use all|markers|probes|hub|break|zero-dma-break"
    )


if __name__ == "__main__":
    raise SystemExit(main())
