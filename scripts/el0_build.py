"""Shared EL0 builder for QEMU scripts (same rustc flags as ``./run-bird``)."""

from __future__ import annotations

import subprocess
from pathlib import Path

TARGET = "aarch64-unknown-none-softfloat"
USB_APPS = frozenset({"usbinit", "usbd", "blkread"})


def _rlib(root: Path, name: str, src: str, out: Path, *, deny_warnings: bool, externs: dict[str, Path]) -> Path:
    lib = out / f"lib{name}.rlib"
    cmd = ["rustc"]
    if deny_warnings:
        cmd += ["-D", "warnings"]
    cmd += [
        "--edition", "2024", "--target", TARGET,
        "--crate-name", name, "--crate-type", "rlib",
        "-C", "panic=abort", "-C", "opt-level=z", "-C", "embed-bitcode=yes",
    ]
    for ext, path in externs.items():
        cmd.append(f"--extern={ext}={path}")
    cmd += [src, "-o", str(lib)]
    subprocess.run(cmd, cwd=root, check=True)
    return lib


def build_userspace(root: Path, out: Path, apps: list[str], *, warnings_as_errors: set[str], cfgs: dict[str, str] | None = None) -> None:
    """Build ``libtempori.rlib``, ``libtempori_usb.rlib`` and each app into ``out/<app>``.

    Apps named in ``warnings_as_errors`` compile with ``-D warnings``. The USB
    apps also link ``tempori_usb``. ``cfgs`` maps an app to its ``--cfg`` option.
    """
    tempori = _rlib(root, "tempori", "userspace/lib.rs", out, deny_warnings=False, externs={})
    usb = _rlib(root, "tempori_usb", "tempori-usb/src/lib.rs", out, deny_warnings=True, externs={})
    for app in apps:
        cmd = ["rustc"]
        if app in warnings_as_errors:
            cmd += ["-D", "warnings"]
        cmd += [
            "--edition", "2024", "--target", TARGET,
            "-C", "panic=abort", "-C", "opt-level=z", "-C", "lto=fat",
            "-C", "link-arg=-Tuserspace/init/init.ld", "-C", "link-arg=-zmax-page-size=4096",
            f"--extern=tempori={tempori}",
        ]
        if app in USB_APPS:
            cmd += [f"-Ldependency={out}", f"--extern=tempori_usb={usb}"]
        if cfgs and app in cfgs:
            cmd += ["--cfg", cfgs[app]]
        cmd += [f"userspace/{app}/main.rs", "-o", str(out / app)]
        subprocess.run(cmd, cwd=root, check=True)


def build_zero_init(root: Path, out: Path) -> None:
    """Build the tiny ``/sbin/init`` stub that usermode-1 validation needs."""
    subprocess.run(
        [
            "rustc", "--edition", "2024", "--target", TARGET,
            "-C", "panic=abort", "-C", "opt-level=s",
            "-C", "link-arg=-Tuserspace/init/init.ld", "-C", "link-arg=-zmax-page-size=4096",
            "userspace/zero-el0/main.rs", "-o", str(out / "init"),
        ],
        cwd=root,
        check=True,
    )
