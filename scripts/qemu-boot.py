#!/usr/bin/env python3
"""Build (unless NO_BUILD=1) and run the kernel under QEMU with serial on stdio (-nographic).

Extra CLI arguments are joined with spaces and passed to QEMU as **`-append`** (DTB
`/chosen/bootargs`), e.g. `python3 scripts/qemu-boot.py mode=test-timer`.

Always supplies a **ustar initrd** at fixed PA (see ``qemu_virt_initrd.INITRD_PHYS_LOAD``) with
``/chosen/linux,initrd-*`` merged into the DTB (bare ELF does not get that from QEMU ``-initrd``
alone). TEMPORI_RAM_MIB selects both DTB and guest RAM (default 64). Requires ``fdtput`` (dtc) on ``PATH``.

Env:
  NO_BUILD=1 — skip `cargo build`
  RTOS_KERNEL_RELEASE=1 — `cargo build --release` and run `target/.../release/kernel`
  USB_XHCI=1 — attach ``qemu-xhci`` + ``usb-storage`` (opt-in; default boot unchanged)
  USB_NO_STORAGE=1 — attach the controller only (no ``usb-storage``)
  USB_QMP=path — QMP server on this unix socket (``qemu_usb.Qmp`` plugs and unplugs devices)
  USB_TRACE=path — log the xHCI slot commands of the guest
  USB_HUB=1 / USB_IMAGE / USB_RW=1 — same knobs as ``scripts/qemu_usb.py`` when USB_XHCI is set

CLI (consumed, not passed to ``-append``):
  --usb-xhci — same as ``USB_XHCI=1``

Exit with an error if QEMU is missing (no silent skip — this target is for humans).
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
from pathlib import Path

from qemu_common import (
    find_qemu,
    kernel_elf,
    qemu_machine,
    repo_root,
)

_SCRIPTS = Path(__file__).resolve().parent
if str(_SCRIPTS) not in sys.path:
    sys.path.insert(0, str(_SCRIPTS))
from qemu_usb import ensure_smoke_image, smoke_image_path, virt_xhci_usb_device_args
from qemu_virt_initrd import INITRD_PHYS_LOAD, merge_virt_dtb_initrd_chosen
from usermode1_common import write_initrd_tar


def _env_flag(name: str) -> bool:
    return os.environ.get(name, "") in ("1", "true", "yes")


def main() -> int:
    mem_mb = int(os.environ.get("TEMPORI_RAM_MIB", "64"))
    if not 48 <= mem_mb <= 3072:
        raise SystemExit("TEMPORI_RAM_MIB must be 48..3072")
    root = repo_root()
    qemu = find_qemu()
    if qemu is None:
        print(
            "qemu-boot: QEMU missing; set QEMU_AARCH64 or install qemu-system-aarch64",
            file=sys.stderr,
        )
        return 1

    raw_words = " ".join(sys.argv[1:]).split()
    usb_xhci = _env_flag("USB_XHCI") or ("--usb-xhci" in raw_words)
    words = [w for w in raw_words if w != "--usb-xhci"]
    counts = [arg[4:] for arg in words if arg.startswith("smp=")]
    count = counts[0] if counts else "1"
    if len(counts)>1 or count not in ("probe", *map(str, range(1,9))):
        raise SystemExit("use smp=1..8 or smp=probe")
    cpus = 2 if count == "probe" else int(count)
    uart1 = "user=drivers" in words or "drivers=virt" in words
    if uart1 and (count=="probe" or cpus<2 or not ("user=drivers" in words or any(w.startswith("dynroot=") for w in words))):
        raise SystemExit("use smp=2..8 and user=drivers or drivers=virt dynroot=/...")
    usb_user = "user=usb" in words
    if usb_user and (count == "probe" or cpus < 2 or uart1 or any(w.startswith(("mode=", "dynroot=")) for w in words)):
        raise SystemExit("use smp=2..8 user=usb (optionally USB_XHCI=1)")
    network = any(w in ("user=net","user=nettest","user=unified") for w in words)
    if network and (count=="probe" or cpus<2 or uart1 or usb_user or any(w.startswith(("mode=", "dynroot=")) for w in words)):
        raise SystemExit("use smp=2..8 user=net or user=nettest")
    users = [w for w in words if w.startswith("user=")]
    if any(w in ("user=dynamic", "user=aspace", "user=bird", "user=proc", "user=caps", "user=heap", "user=heap-fault", "user=load", "user=contract", "user=cycle", "user=donate", "user=pi", "user=pi-fault", "user=quad", "user=gone") for w in users):
        if cpus < 3 or len(users) != 1 or any(w.startswith("mode=") for w in words):
            raise SystemExit("use ./run-bird smp=3..8 user=pi or user=pi-fault without mode=")
    jobs = [w for w in words if w.startswith("job=")]
    if jobs or "user=preempt" in users or "user=local" in users:
        if count == "probe" or cpus < 2 or (jobs and users) or len(users)>1 or any(w.startswith("mode=") for w in words):
            raise SystemExit("use smp=2..8 and either job=CPU:/path or user=preempt")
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
        if cpus > 1 and count != "probe":
            cmd.extend(["--features", "smp"])
        if release:
            cmd.append("--release")
        if any(arg.startswith("mode=test-hard-realtime") for arg in " ".join(sys.argv[1:]).split()):
            cmd.extend(["--features", "rt-bench"])
        subprocess.run(cmd, cwd=root, check=True)

    elf = kernel_elf(root, release=release)
    if not elf.is_file():
        print(f"qemu-boot: kernel binary missing: {elf}", file=sys.stderr)
        return 1

    machine = qemu_machine()

    with tempfile.NamedTemporaryFile(prefix="rtos-initrd-", suffix=".tar", delete=False) as it:
        try:
            init = os.environ.get("TEMPORI_INIT")
            bindir = os.environ.get("TEMPORI_BIN")
            write_initrd_tar(it.name, Path(init).read_bytes() if init else None,
                             Path(bindir) if bindir else None)
        except OSError as e:
            print(f"qemu-boot: could not write initrd: {e}", file=sys.stderr)
            return 1
        initrd_path = Path(it.name)

    with tempfile.NamedTemporaryFile(prefix="rtos-virt-base-", suffix=".dtb", delete=False) as b:
        base_dtb = Path(b.name)
    with tempfile.NamedTemporaryFile(prefix="rtos-virt-merged-", suffix=".dtb", delete=False) as m:
        merged_dtb = Path(m.name)

    try:
        merge_virt_dtb_initrd_chosen(
            qemu,
            machine,
            base_dtb,
            merged_dtb,
            initrd_path,
            load_addr=INITRD_PHYS_LOAD, cpus=cpus, mem_mb=mem_mb, uart1=uart1,
        )
        if os.environ.get("TEMPORI_AS_OOM") == "1" and "user=aspace" in users:
            length = (mem_mb << 20) - 48 * 4096
            subprocess.run(["fdtput", "-p", "-t", "x", str(merged_dtb),
                            "/reserved-memory/as-test@40000000", "reg",
                            "0", "40000000", "0", f"{length:x}"], check=True)
        if os.environ.get("TEMPORI_TEST_RESERVE_TOP") == "1":
            start = 0x40000000 + (mem_mb << 20) - 8192
            node = f"/reserved-memory/test@{start:x}"
            subprocess.run(["fdtput", "-p", "-t", "x", str(merged_dtb), node, "reg",
                            "0", f"{start:x}", "0", "2000"], check=True)
    except (FileNotFoundError, subprocess.CalledProcessError, OSError, ValueError) as e:
        print(f"qemu-boot: initrd DTB merge failed: {e}", file=sys.stderr)
        initrd_path.unlink(missing_ok=True)
        base_dtb.unlink(missing_ok=True)
        merged_dtb.unlink(missing_ok=True)
        return 1

    cmd = [
        qemu,
        "-M",
        machine,
        "-m",
        str(mem_mb),
        "-cpu",
        "cortex-a72",
        "-smp", str(cpus),
        "-nographic",
        "-dtb",
        str(merged_dtb),
        "-device",
        f"loader,file={initrd_path},addr={INITRD_PHYS_LOAD},force-raw=on",
        "-kernel",
        str(elf),
    ]
    if network:
        socket_path = os.environ.get("TEMPORI_NET_SOCKET")
        if socket_path and "," in socket_path:
            raise SystemExit("invalid network socket path")
        backend = ("stream,id=lan,addr.type=unix,addr.path="+socket_path+",server=off"
                   if socket_path else "user,id=lan,restrict=on")
        cmd.extend(["-global","virtio-mmio.force-legacy=false","-netdev",backend,
                    "-device","virtio-net-device,netdev=lan,bus=virtio-mmio-bus.0,mac=52:54:00:12:34:56"])
    if usb_xhci:
        image_env = os.environ.get("USB_IMAGE")
        image = ensure_smoke_image(Path(image_env) if image_env else smoke_image_path())
        cmd.extend(
            virt_xhci_usb_device_args(
                image,
                hub=_env_flag("USB_HUB"),
                hub_port=int(os.environ.get("USB_HUB_PORT", "1")),
                readonly=not _env_flag("USB_RW"),
                storage=not _env_flag("USB_NO_STORAGE"),
            )
        )
        qmp = os.environ.get("USB_QMP")
        if qmp:
            cmd.extend(["-qmp", f"unix:{qmp},server=on,wait=off"])
        trace = os.environ.get("USB_TRACE")
        if trace:
            cmd.extend(["-trace", "enable=usb_xhci_slot_*", "-D", trace])
    if uart1:
        cmd.extend(["-serial","mon:stdio","-serial",os.environ.get("TEMPORI_UART1","null")])
    append = " ".join(words).strip()
    if append:
        cmd.extend(["-append", append])

    try:
        return subprocess.run(cmd, cwd=root).returncode
    finally:
        initrd_path.unlink(missing_ok=True)
        base_dtb.unlink(missing_ok=True)
        merged_dtb.unlink(missing_ok=True)


if __name__ == "__main__":
    raise SystemExit(main())
