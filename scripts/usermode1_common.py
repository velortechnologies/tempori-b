"""Minimal AArch64 ELF + ustar tar for usermode-1 QEMU/Pi initrd smoke (keep in sync with `kernel` tests)."""

from __future__ import annotations

from pathlib import Path
import io
import struct
import tarfile


def minimal_aarch64_elf64_exec() -> bytes:
    """Same layout as `kernel::elf_aarch64::synth_elf_exec` (one PT_LOAD)."""
    ehdr, phdr = 64, 56
    filesz = ehdr + phdr
    b = bytearray(filesz)
    b[0:4] = b"\x7fELF"
    b[4], b[5], b[6] = 2, 1, 1
    struct.pack_into("<HHIQQQIHHHHHH", b, 16, 2, 0xB7, 1, 0x400000, ehdr, 0, 0, 64, 56, 1, 0, 0, 0)
    p = ehdr
    struct.pack_into("<IIQQQQQQ", b, p, 1, 5, 0, 0x400000, 0x400000, filesz, 0x1000, 0x10000)
    return bytes(b)


def write_initrd_tar(path: str, init: bytes | None = None, bindir: Path | None = None) -> None:
    """Write an uncompressed ustar containing `sbin/init` (→ `/sbin/init`) with a tiny valid ELF."""
    elf = minimal_aarch64_elf64_exec() if init is None else init
    bio = io.BytesIO()
    with tarfile.open(fileobj=bio, mode="w:", format=tarfile.USTAR_FORMAT) as tf:
        for name in ("bin/", "dev/"):
            folder = tarfile.TarInfo(name)
            folder.type = tarfile.DIRTYPE
            folder.mode = 0o755
            tf.addfile(folder)
        if bindir is not None:
            for name in ("bsh", "ls", "env", "cat", "barectl", "motor-demo"):
                if name in ("barectl", "motor-demo") and not (bindir / name).exists():
                    continue
                program = (bindir / name).read_bytes()
                item = tarfile.TarInfo("bin/" + name)
                item.mode = 0o755
                item.size = len(program)
                tf.addfile(item, io.BytesIO(program))
            for program_path in sorted((bindir / "bin").glob("*")):
                program = program_path.read_bytes()
                item = tarfile.TarInfo("bin/" + program_path.name)
                item.mode = 0o755
                item.size = len(program)
                tf.addfile(item, io.BytesIO(program))
        hostname = b"tempori-b\n"
        config = tarfile.TarInfo("etc/hostname")
        config.size = len(hostname)
        tf.addfile(config, io.BytesIO(hostname))
        ti = tarfile.TarInfo(name="sbin/init")
        ti.size = len(elf)
        ti.mtime = 0
        ti.mode = 0o644
        ti.type = tarfile.REGTYPE
        tf.addfile(ti, io.BytesIO(elf))
        if bindir is not None:
            for name in ("capd", "procd", "captest", "pltest", "bird", "ascheck", "aschild", "dyninit", "dynchild", "barecheck", "barefault", "motor-bench", "motor-mode", "encoder", "devinit", "dhcpd", "cyw43455", "broadcom-genet", "ethercatd", "ecprobe", "ecat-ctl", "imuread", "imud", "ioinit", "i2ccheck", "gpiod", "i2cd", "drvinit", "uartd", "dmad", "usbinit", "usbd", "blkread", "netinit", "virtio-netd", "netd", "udpd", "vfsd", "beacon", "bareio", "bareignore", "broot", "bclient"):
                if not (bindir / name).exists():
                    continue
                program = (bindir / name).read_bytes()
                item = tarfile.TarInfo("sbin/" + name)
                item.mode = 0o755
                item.size = len(program)
                tf.addfile(item, io.BytesIO(program))
    with open(path, "wb") as f:
        f.write(bio.getvalue())
