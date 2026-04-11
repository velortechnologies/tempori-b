#!/usr/bin/env python3
"""Full Pi 5 lab rite: build rpi5 ELF → raw ``kernel*.img`` → ``scp`` → flash **/dev/sda1** on **PI5_HOST** → power → serial banner.

**DESTRUCTIVE** on the management host: overwrites the active kernel file on the FAT boot partition.

Requires:

- ``PI5_HOST`` (e.g. ``root@10.90.1.120``)
- **Flash acknowledgment** (one of): ``PI5_I_WILL_FLASH_SDA=1`` (flesh), or ``PI5_AUTOMATED_RITE=1``
  (machine spirit / CI in a **trusted** lab — same destructive scope). Omit when ``PI5_SKIP_FLASH=1``.

Flow (Logis / Ferrum order):

1. Local: ``RTOS_BOARD=rpi5`` ``cargo build`` (unless ``PI5_NO_BUILD=1`` or ``PI5_IMG``).
2. Local: ``objcopy --strip-all -O binary`` → temporary image (skipped when ``PI5_IMG`` points at a raw ``.img``).
3. ``scp`` image to host ``/tmp/temporis_kernel.img``.
4. Remote: ``devboard off``, mount ``PI5_BOOT_PART`` (default ``/dev/sda1``), pick target kernel: **`config.txt`
   ``kernel=`` basename first** (what firmware loads), else ``kernel_2712.img`` if present, else ``kernel8.img``,
   else default ``kernel8.img``; copy image, unmount, ``devboard on``.
5. Remote: verify ``sha256`` of staging image, mount boot FAT, ensure ``enable_uart=1`` in ``config.txt`` (GPIO
   mux), flash kernel, verify on-FAT hash, ``devboard on``, immediate serial capture.
6. Assert full stage0 banner, **or** Rust probe line if ``PI5_PROBE_BUILD=1``, **or** C probe
   ``it works`` if ``PI5_EXPECT_C_PROBE=1`` (use with ``PI5_IMG=experiments/pi-c-probe/probe.img``).

Env:

- ``PI5_BOOT_PART`` — boot FAT device on **management host** (default ``/dev/sda1``).
- ``PI5_SERIAL``, ``PI5_SMOKE_TIMEOUT``, ``PI5_SSH_OPTS`` — same as ``pi5-smoke``.
- ``PI5_NO_BUILD``, ``OBJCOPY``, ``PI5_RELEASE=1`` / ``RTOS_KERNEL_RELEASE=1`` for release ELF.
- ``PI5_SKIP_FLASH=1`` — do not SSH flash (serial capture only, after you prepared the board).
- ``PI5_REMOTE_OBJCOPY=1`` — ``scp`` the ELF to the management host and run ``aarch64-linux-gnu-objcopy``
  there (when the runner has no local ``llvm-objcopy``). Override binary with ``PI5_REMOTE_OBJCOPY_BIN``.
- ``PI5_PROBE_BUILD=1`` — build with ``--features pi5-probe`` (UART-only spam); serial pass uses probe line, not full banner.
- ``PI5_IMG`` — path to a **raw** AArch64 image (e.g. ``experiments/pi-c-probe/probe.img``); skips cargo/objcopy; ``scp`` as the flashed kernel.
- ``PI5_EXPECT_C_PROBE=1`` — serial pass looks for ``it works`` (minimal C probe); implies dual-baud default like other probes.
- ``PI5_EXPECT_FERRUM_BANG=1`` — serial pass looks for early-wire ``012!34`` after relocate (meeting ``pi-c``).
- ``PI5_DUAL_BAUD`` — same as ``pi5-smoke`` (115200 + 9600); default on for probe builds / ``PI5_EXPECT_PROBE``.
- ``PI5_MIRROR_STANDARD_KERNELS=1`` — after the primary copy, also write the **same** image to
  ``kernel_2712.img`` and ``kernel8.img`` with sha256 checks (Ferrum: remove filename-arbitration doubt).
- ``PI5_FORCE_KERNEL8=1`` — rewrite ``config.txt`` so firmware loads ``kernel=kernel8.img`` (bare-metal
  bring-up: Pi firmware treats ``kernel_2712.img`` differently from a raw ``kernel8.img`` even when both
  files are identical — see ``rtos/meetings/pi-2``).
- When **not** mirroring: if the **other** standard slot (``kernel_2712.img`` / ``kernel8.img``) still exists
  with a **different** sha256 than the flashed image, the rite prints a **WARNING** (e.g. Linux left in sibling
  slot while firmware loads the primary target).
"""

from __future__ import annotations


import os
import shlex
import subprocess
import sys
import tempfile
from pathlib import Path

from qemu_common import kernel_elf, repo_root

from pi5_common import (
    capture_pi5_serial,
    check_pi5_banner,
    check_pi5_c_probe,
    check_pi5_ferrum_bang,
    check_pi5_probe,
    dual_baud_wanted,
    find_objcopy,
    maybe_build_rpi5,
    parse_ssh_opts,
    remote_sha256_hex,
    sha256_hex_file,
    ssh_bash,
)


def flash_acknowledged() -> bool:
    return os.environ.get("PI5_I_WILL_FLASH_SDA") == "1" or os.environ.get(
        "PI5_AUTOMATED_RITE"
    ) == "1"


def main() -> int:
    host = os.environ.get("PI5_HOST", "").strip()
    if not host:
        print("pi5-full-rite: PI5_HOST is required", file=sys.stderr)
        return 1

    if os.environ.get("PI5_AUTOMATED_RITE") == "1":
        print(
            "pi5-full-rite: PI5_AUTOMATED_RITE=1 (machine-spirit / CI acknowledgment in use)",
            file=sys.stderr,
        )

    root = repo_root()
    custom_img: Path | None = None
    raw_img = os.environ.get("PI5_IMG", "").strip()
    if raw_img:
        p = Path(raw_img)
        if not p.is_absolute():
            p = root / p
        p = p.resolve()
        if not p.is_file():
            print(f"pi5-full-rite: PI5_IMG is not a file: {p}", file=sys.stderr)
            return 1
        custom_img = p
        print(f"pi5-full-rite: PI5_IMG={custom_img} (skip cargo/objcopy)", file=sys.stderr)

    boot_part = os.environ.get("PI5_BOOT_PART", "/dev/sda1")
    serial_path = os.environ.get("PI5_SERIAL", "/dev/ttyUSB0")
    timeout = float(os.environ.get("PI5_SMOKE_TIMEOUT", "45"))
    ssh_extra = parse_ssh_opts(os.environ.get("PI5_SSH_OPTS", ""))
    skip_flash = os.environ.get("PI5_SKIP_FLASH") == "1"

    if not skip_flash and not flash_acknowledged():
        print(
            "pi5-full-rite: set PI5_I_WILL_FLASH_SDA=1 or PI5_AUTOMATED_RITE=1 to acknowledge "
            "flashing the boot partition on PI5_HOST (default /dev/sda1), or PI5_SKIP_FLASH=1 "
            "for serial only.",
            file=sys.stderr,
        )
        return 1

    release = (
        os.environ.get("PI5_RELEASE") == "1"
        or os.environ.get("RTOS_KERNEL_RELEASE") == "1"
    )
    elf = kernel_elf(root, release=release)
    remote_img = "/tmp/temporis_kernel.img"

    print(f"pi5-full-rite: PI5_HOST={host} BOOT_PART={boot_part} SERIAL={serial_path}")

    if skip_flash:
        print(
            "pi5-full-rite: PI5_SKIP_FLASH=1 — skipping SD flash over SSH; serial only",
            file=sys.stderr,
        )
        probe_phase = (
            os.environ.get("PI5_PROBE_BUILD") == "1"
            or os.environ.get("PI5_EXPECT_PROBE") == "1"
            or os.environ.get("PI5_EXPECT_C_PROBE") == "1"
            or os.environ.get("PI5_EXPECT_FERRUM_BANG") == "1"
        )
        try:
            text = capture_pi5_serial(
                host,
                serial_path,
                timeout,
                ssh_extra,
                remote=True,
                devboard_reset=os.environ.get("PI5_DEVBOARD_RESET") == "1",
                dual_baud=dual_baud_wanted(),
                probe_repeated_tx=probe_phase,
            )
        except OSError as e:
            print(f"pi5-full-rite: serial: {e}", file=sys.stderr)
            return 1
    else:
        if custom_img is None:
            maybe_build_rpi5(root)
        if custom_img is None and not elf.is_file():
            print(f"pi5-full-rite: missing ELF: {elf}", file=sys.stderr)
            return 1

        remote_elf = "/tmp/temporis_kernel.elf"
        remote_objcopy = os.environ.get("PI5_REMOTE_OBJCOPY") == "1"
        oc_remote_bin = os.environ.get("PI5_REMOTE_OBJCOPY_BIN", "aarch64-linux-gnu-objcopy")

        expected_sha: str | None = None
        try:
            if custom_img is not None:
                expected_sha = sha256_hex_file(custom_img)
                print(
                    f"pi5-full-rite: sha256(PI5_IMG before scp)={expected_sha}",
                    file=sys.stderr,
                )
                subprocess.run(
                    ["scp", *ssh_extra, str(custom_img), f"{host}:{remote_img}"],
                    check=True,
                )
                remote_h = remote_sha256_hex(host, remote_img, ssh_extra)
                if remote_h != expected_sha:
                    print(
                        f"pi5-full-rite: sha256 mismatch after scp "
                        f"(local {expected_sha} vs remote {remote_h})",
                        file=sys.stderr,
                    )
                    return 1
                print("pi5-full-rite: staging sha256 matches after scp", file=sys.stderr)
            elif remote_objcopy:
                print(
                    f"pi5-full-rite: PI5_REMOTE_OBJCOPY=1 ELF={elf} -> {host}:{remote_elf} "
                    f"via {oc_remote_bin}",
                    file=sys.stderr,
                )
                subprocess.run(
                    ["scp", *ssh_extra, str(elf), f"{host}:{remote_elf}"],
                    check=True,
                )
                q_oc = shlex.quote(oc_remote_bin)
                q_elf = shlex.quote(remote_elf)
                q_img_r = shlex.quote(remote_img)
                conv = (
                    f"set -euo pipefail\ncommand -v {q_oc} >/dev/null\n"
                    f"{q_oc} --strip-all -O binary {q_elf} {q_img_r}\n"
                )
                r_conv = ssh_bash(host, conv, ssh_extra, timeout=120.0)
                if r_conv.returncode != 0:
                    err = r_conv.stderr.decode("utf-8", errors="replace").strip()
                    print(f"pi5-full-rite: remote objcopy failed: {err}", file=sys.stderr)
                    return 1
                expected_sha = remote_sha256_hex(host, remote_img, ssh_extra)
                print(
                    f"pi5-full-rite: sha256(staging on mgmt host after objcopy)={expected_sha}",
                    file=sys.stderr,
                )
            else:
                objcopy = find_objcopy()
                print(f"pi5-full-rite: objcopy={objcopy}")
                print(f"pi5-full-rite: ELF={elf}")

                with tempfile.NamedTemporaryFile(
                    prefix="temporis-kernel-", suffix=".img", delete=False
                ) as tmp:
                    local_bin = Path(tmp.name)

                try:
                    subprocess.run(
                        [objcopy, "--strip-all", "-O", "binary", str(elf), str(local_bin)],
                        check=True,
                    )
                    expected_sha = sha256_hex_file(local_bin)
                    print(
                        f"pi5-full-rite: sha256(local binary before scp)={expected_sha}",
                        file=sys.stderr,
                    )
                    subprocess.run(
                        ["scp", *ssh_extra, str(local_bin), f"{host}:{remote_img}"],
                        check=True,
                    )
                    remote_h = remote_sha256_hex(host, remote_img, ssh_extra)
                    if remote_h != expected_sha:
                        print(
                            f"pi5-full-rite: sha256 mismatch after scp "
                            f"(local {expected_sha} vs remote {remote_h})",
                            file=sys.stderr,
                        )
                        return 1
                    print("pi5-full-rite: staging sha256 matches after scp", file=sys.stderr)
                finally:
                    local_bin.unlink(missing_ok=True)
        except (OSError, subprocess.CalledProcessError, FileNotFoundError) as e:
            print(f"pi5-full-rite: objcopy/scp failed: {e}", file=sys.stderr)
            if isinstance(e, FileNotFoundError):
                print(
                    "pi5-full-rite: hint: set PI5_REMOTE_OBJCOPY=1 to strip on PI5_HOST",
                    file=sys.stderr,
                )
            return 1

        if not expected_sha:
            print("pi5-full-rite: internal error: no sha256 for flash image", file=sys.stderr)
            return 1

        mirror_std = os.environ.get("PI5_MIRROR_STANDARD_KERNELS") == "1"
        if mirror_std:
            print(
                "pi5-full-rite: PI5_MIRROR_STANDARD_KERNELS=1 — will also flash "
                "kernel_2712.img + kernel8.img",
                file=sys.stderr,
            )
        if os.environ.get("PI5_FORCE_KERNEL8") == "1":
            print(
                "pi5-full-rite: PI5_FORCE_KERNEL8=1 — will set kernel=kernel8.img in config.txt",
                file=sys.stderr,
            )

        q_boot = shlex.quote(boot_part)
        q_img = shlex.quote(remote_img)
        q_exp = shlex.quote(expected_sha)
        mir_flag = "1" if mirror_std else "0"
        force_k8 = os.environ.get("PI5_FORCE_KERNEL8") == "1"
        fk8_flag = "1" if force_k8 else "0"
        remote_script = f"""set -euo pipefail
BOOT_DEV={q_boot}
MP=/mnt/temporis_pi5_rite
REMOTE_IMG={q_img}
EXPECTED_SHA256={q_exp}
MIRROR_PI5={mir_flag}
PI5_FORCE_KERNEL8={fk8_flag}
echo "pi5-full-rite[remote]: BOOT_DEV=$BOOT_DEV REMOTE_IMG=$REMOTE_IMG MIRROR_PI5=$MIRROR_PI5 PI5_FORCE_KERNEL8=$PI5_FORCE_KERNEL8"
"""
        remote_script += """
command -v devboard >/dev/null
devboard off
sleep 3
"""
        remote_script += """
SUM_STAGED=$(sha256sum "$REMOTE_IMG" | awk '{print $1}')
echo "pi5-full-rite[remote]: sha256(staged)=$SUM_STAGED expect=$EXPECTED_SHA256"
if [[ "$SUM_STAGED" != "$EXPECTED_SHA256" ]]; then
  echo "pi5-full-rite[remote]: ERROR: staged kernel sha256 mismatch (pre-mount)"
  exit 1
fi
"""
        remote_script += """
lsblk -o NAME,SIZE,FSTYPE,LABEL "$BOOT_DEV" 2>/dev/null || true
lsblk 2>/dev/null || true
FS=$(lsblk -no FSTYPE "$BOOT_DEV" 2>/dev/null | head -1 | tr -d ' ')
echo "pi5-full-rite[remote]: FSTYPE($BOOT_DEV)=$FS"
if [[ "$FS" != "vfat" ]]; then
  echo "pi5-full-rite[remote]: ERROR: expected vfat on boot partition (refuse to mount)"
  exit 1
fi
mkdir -p "$MP"
mount "$BOOT_DEV" "$MP"

CFG="$MP/config.txt"
echo "pi5-full-rite[remote]: config.txt (enable_uart / arm_64bit / kernel hints):"
if [[ -f "$CFG" ]]; then
  grep -iE '^[[:space:]]*(enable_uart|arm_64bit|kernel)[[:space:]]*=' "$CFG" 2>/dev/null || echo "(no matching keys)"
  if grep -qiE '^[[:space:]]*arm_64bit[[:space:]]*=[[:space:]]*0\\>' "$CFG"; then
    echo "pi5-full-rite[remote]: WARNING: arm_64bit=0 may block AArch64 raw kernel"
  fi
  if grep -qiE '^[[:space:]]*enable_uart[[:space:]]*=[[:space:]]*0\\>' "$CFG"; then
    echo "pi5-full-rite[remote]: WARNING: enable_uart=0 — serial may be silent for bare metal"
  elif ! grep -qiE '^[[:space:]]*enable_uart[[:space:]]*=' "$CFG"; then
    echo "enable_uart=1" >> "$CFG"
    echo "pi5-full-rite[remote]: appended enable_uart=1 (GPIO UART mux)"
  fi
else
  echo "enable_uart=1" > "$CFG"
  echo "pi5-full-rite[remote]: created config.txt with enable_uart=1"
fi

if [[ "$PI5_FORCE_KERNEL8" == "1" ]]; then
  tmpc=$(mktemp)
  grep -viE '^[[:space:]]*kernel[[:space:]]*=' "$CFG" > "$tmpc" || true
  echo "kernel=kernel8.img" >> "$tmpc"
  mv "$tmpc" "$CFG"
  echo "pi5-full-rite[remote]: PI5_FORCE_KERNEL8 — config.txt now forces kernel=kernel8.img (pi-2 bare-metal)"
fi

KCFG_RAW=""
if [[ -f "$CFG" ]] && grep -qiE '^[[:space:]]*kernel[[:space:]]*=' "$CFG"; then
  KCFG_RAW=$(grep -iE '^[[:space:]]*kernel[[:space:]]*=' "$CFG" | head -1 | sed 's/[[:space:]]*#.*//' | sed 's/.*=//' | tr -d '[:space:]')
fi
KCFG=""
if [[ -n "$KCFG_RAW" ]]; then
  KCFG=$(basename "$KCFG_RAW")
fi

KNAME=""
if [[ -n "$KCFG" ]]; then
  KNAME="$KCFG"
  echo "pi5-full-rite[remote]: slot from config.txt kernel= → $KNAME"
else
  if [[ -f "$MP/kernel_2712.img" ]]; then KNAME=kernel_2712.img
  elif [[ -f "$MP/kernel8.img" ]]; then KNAME=kernel8.img
  fi
  [[ -n "$KNAME" ]] || KNAME=kernel8.img
  echo "pi5-full-rite[remote]: no kernel= in config — auto slot → $KNAME"
fi

echo "pi5-full-rite[remote]: kernel images on boot partition (pre-flash):"
ls -la "$MP"/kernel*.img 2>/dev/null || echo "(no kernel*.img)"
echo "pi5-full-rite[remote]: target file: $MP/$KNAME"

if [[ -z "$KCFG" && -f "$MP/kernel_2712.img" && -f "$MP/kernel8.img" ]]; then
  echo "pi5-full-rite[remote]: NOTE: both kernel_2712.img and kernel8.img exist; auto picked $KNAME (2712 wins)"
fi
if [[ -n "$KCFG" && -f "$MP/kernel_2712.img" && "$KNAME" != "kernel_2712.img" ]]; then
  echo "pi5-full-rite[remote]: WARNING: firmware loads $KNAME via config — kernel_2712.img on FAT may be stale"
fi

cp "$REMOTE_IMG" "$MP/$KNAME"
sync

if [[ "$MIRROR_PI5" == "1" ]]; then
  echo "pi5-full-rite[remote]: mirroring image to kernel_2712.img and kernel8.img"
  cp "$REMOTE_IMG" "$MP/kernel_2712.img"
  cp "$REMOTE_IMG" "$MP/kernel8.img"
  sync
fi

ls -la "$MP/$KNAME"
SUM_FAT=$(sha256sum "$MP/$KNAME" | awk '{print $1}')
echo "pi5-full-rite[remote]: sha256(on FAT) $KNAME=$SUM_FAT"
if [[ "$SUM_FAT" != "$EXPECTED_SHA256" ]]; then
  echo "pi5-full-rite[remote]: ERROR: FAT kernel sha256 mismatch after cp/sync"
  exit 1
fi

if [[ "$MIRROR_PI5" == "1" ]]; then
  for f in kernel_2712.img kernel8.img; do
    hf=$(sha256sum "$MP/$f" | awk '{print $1}')
    echo "pi5-full-rite[remote]: sha256(on FAT) $f=$hf"
    if [[ "$hf" != "$EXPECTED_SHA256" ]]; then
      echo "pi5-full-rite[remote]: ERROR: FAT $f sha256 mismatch after mirror"
      exit 1
    fi
  done
fi

if [[ "$MIRROR_PI5" != "1" ]]; then
  for other in kernel_2712.img kernel8.img; do
    [[ "$other" == "$KNAME" ]] && continue
    op="$MP/$other"
    if [[ -f "$op" ]]; then
      ho=$(sha256sum "$op" | awk '{print $1}')
      if [[ "$ho" != "$EXPECTED_SHA256" ]]; then
        echo "pi5-full-rite[remote]: WARNING: $other not rewritten this run — SHA256=$ho (flashed $KNAME only). Often: Linux/sibling image left in the other slot; firmware still loads $KNAME per config/auto rules."
      fi
    fi
  done
fi

echo "pi5-full-rite[scroll-evidence]: paste with serial capture into Tabularium rtos/meetings/pi-2"
echo "pi5-full-rite[scroll-evidence]: KERNEL_ON_FAT=$KNAME"
echo "pi5-full-rite[scroll-evidence]: CONFIG_KERNEL_BASENAME=${KCFG:-none}"
echo "pi5-full-rite[scroll-evidence]: MIRROR_STANDARD_KERNELS=$MIRROR_PI5"
echo "pi5-full-rite[scroll-evidence]: SHA256_PRIMARY_ON_FAT=$SUM_FAT"
echo "pi5-full-rite[scroll-evidence]: ls_kernel_star_img:"
ls -la "$MP"/kernel*.img 2>/dev/null || true
echo "pi5-full-rite[scroll-evidence]: sha256_each_kernel_img:"
shopt -s nullglob
for img in "$MP"/kernel*.img; do
  b=$(basename "$img")
  h=$(sha256sum "$img" | awk '{print $1}')
  echo "pi5-full-rite[scroll-evidence]:   $b $h"
done
shopt -u nullglob
echo "pi5-full-rite[scroll-evidence]: config.txt (enable_uart / arm_64bit / kernel):"
grep -iE '^[[:space:]]*(enable_uart|arm_64bit|kernel)[[:space:]]*=' "$CFG" 2>/dev/null || true
echo "pi5-full-rite[scroll-evidence]: compare sha256_each_kernel_img — mismatched sibling + WARNING above means two different kernels on FAT (meeting pi-2 / Ferrum)"
umount "$MP"
rmdir "$MP" 2>/dev/null || true
"""
        t_cap = max(1, int(timeout + 0.999))
        q_serial = shlex.quote(serial_path)
        dual = dual_baud_wanted()
        probe_phase = (
            os.environ.get("PI5_PROBE_BUILD") == "1"
            or os.environ.get("PI5_EXPECT_C_PROBE") == "1"
            or os.environ.get("PI5_EXPECT_FERRUM_BANG") == "1"
        )
        if dual:
            if probe_phase:
                remote_script += f"""
devboard on
echo "pi5-full-rite[remote]: devboard on — dual baud probe capture (Ferrum gate)"
sleep 2
set +e
echo "=== pi5 serial capture baud=115200 ==="
stty -F {q_serial} 115200 raw -echo 2>/dev/null || true
timeout {t_cap} cat {q_serial} || true
echo "=== pi5 serial capture baud=9600 ==="
stty -F {q_serial} 9600 raw -echo 2>/dev/null || true
timeout {t_cap} cat {q_serial}
ec=$?
set -euo pipefail
[[ "$ec" -eq 0 || "$ec" -eq 124 ]]
"""
            else:
                remote_script += f"""
devboard on
echo "pi5-full-rite[remote]: devboard on — dual baud banner capture (two boots)"
sleep 2
set +e
echo "=== pi5 serial capture baud=115200 ==="
stty -F {q_serial} 115200 raw -echo 2>/dev/null || true
timeout {t_cap} cat {q_serial} || true
command -v devboard >/dev/null && {{ devboard off >/dev/null 2>&1; sleep 3; devboard on >/dev/null 2>&1; sleep 3; }} || true
echo "=== pi5 serial capture baud=9600 ==="
stty -F {q_serial} 9600 raw -echo 2>/dev/null || true
timeout {t_cap} cat {q_serial}
ec=$?
set -euo pipefail
[[ "$ec" -eq 0 || "$ec" -eq 124 ]]
"""
        else:
            remote_script += f"""
devboard on
echo "pi5-full-rite[remote]: devboard on — serial capture follows (stage0 banner is one-shot)"
sleep 2
set +e
stty -F {q_serial} 115200 raw -echo 2>/dev/null || true
timeout {t_cap} cat {q_serial}
ec=$?
set -euo pipefail
[[ "$ec" -eq 0 || "$ec" -eq 124 ]]
"""

        serial_ssh_timeout = 240.0 + float(t_cap) * (2.0 if dual else 1.0)
        if dual and not probe_phase:
            serial_ssh_timeout += 45.0
        r = ssh_bash(
            host,
            remote_script,
            ssh_extra,
            timeout=serial_ssh_timeout + 30.0,
        )
        if r.returncode != 0:
            out = r.stdout.decode("utf-8", errors="replace")
            err = r.stderr.decode("utf-8", errors="replace")
            print("pi5-full-rite: remote flash script failed", file=sys.stderr)
            if out.strip():
                print(out, file=sys.stderr)
            if err.strip():
                print(err, file=sys.stderr)
            return 1
        out = r.stdout.decode("utf-8", errors="replace")
        if out.strip():
            print(out)
        text = out

    c_probe = os.environ.get("PI5_EXPECT_C_PROBE") == "1"
    ferrum = os.environ.get("PI5_EXPECT_FERRUM_BANG") == "1"
    rust_probe = os.environ.get("PI5_PROBE_BUILD") == "1" or os.environ.get(
        "PI5_EXPECT_PROBE"
    ) == "1"
    if c_probe:
        err = check_pi5_c_probe(text)
    elif ferrum:
        err = check_pi5_ferrum_bang(text)
    elif rust_probe:
        err = check_pi5_probe(text)
    else:
        err = check_pi5_banner(text)
    if err is not None:
        print(f"pi5-full-rite: {err}", file=sys.stderr)
        print(text[-4000:], file=sys.stderr)
        return 1

    phase = "flash + " if not skip_flash else ""
    if c_probe:
        ok_tail = "C probe `it works` on serial"
    elif ferrum:
        ok_tail = "Ferrum `!` on serial (pi-c)"
    elif rust_probe:
        ok_tail = "pi5 probe line on serial"
    else:
        ok_tail = "boot banner + EL1 + Board: rpi5"
    print(f"pi5-full-rite: ok ({phase}{ok_tail})")
    print(
        "pi5-full-rite: Ferrum — next meeting entry is **raw serial** (+ boot evidence lines) "
        "in Tabularium rtos/meetings/pi-2",
        file=sys.stderr,
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
