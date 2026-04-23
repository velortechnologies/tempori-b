#!/usr/bin/env python3
"""Pi 5 lab: build rpi5 ELF → raw ``kernel*.img`` → ``scp`` → flash **/dev/sda1** on **PI5_HOST** → optional UART capture + serial gates.

Fast path: set ``PI5_SKIP_SERIAL=1`` (``just flash <mode>``) to stop after FAT kernel + ``cmdline.txt`` — no ``cat`` on serial, no ``PI5_EXPECT_*`` checks.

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
- ``PI5_EXPECT_FERRUM_BANG=1`` — dual-baud serial capture rite; pass = full stage0 banner (asm ``012!34`` markers removed).
- ``PI5_DUAL_BAUD`` — same as ``pi5-smoke`` (115200 + 9600); default on for probe builds / ``PI5_EXPECT_PROBE``.
- ``PI5_MIRROR_STANDARD_KERNELS=1`` — after the primary copy, also write the **same** image to
  ``kernel_2712.img`` and ``kernel8.img`` with sha256 checks (Ferrum: remove filename-arbitration doubt).
- ``PI5_FORCE_KERNEL8=1`` — rewrite ``config.txt`` so firmware loads ``kernel=kernel8.img`` (bare-metal
  bring-up: Pi firmware treats ``kernel_2712.img`` differently from a raw ``kernel8.img`` even when both
  files are identical — see ``rtos/meetings/pi-2``).
- ``PI5_CMDLINE_MODE=<token>`` — while the boot FAT is mounted, merge ``mode=<token>`` into
  ``cmdline.txt`` (strip prior ``mode=`` words, preserve other tokens). Pi firmware passes this into
  FDT ``/chosen/bootargs`` (meeting ``ipc-pi5``). Example: ``PI5_CMDLINE_MODE=test-ipc``.
- ``PI5_CMDLINE_MINIMAL_BARE_METAL=1`` — with ``PI5_CMDLINE_MODE`` set: replace ``cmdline.txt`` with
  ``console=serial0,115200 mode=<token>`` only (drops ``rdinit=``, ``init=``, duplicate consoles, etc.).
  Use for bare-metal harnesses when the FAT still carries a Linux rescue cmdline.
- ``PI5_STRIP_CMDLINE_MODE=1`` — remove every ``mode=*`` token from ``cmdline.txt`` and do **not** add
  a replacement (default kernel bootargs / no ``mode=``). Ignored when ``PI5_CMDLINE_MODE`` is set.
- ``PI5_EXPECT_TEST_IPC=1`` — serial pass requires IPC demo lines (not the figlet banner); default
  ``PI5_TEST_IPC_MIN_LINES=20``. Implies single baud unless ``PI5_DUAL_BAUD=1``. Suggest
  ``PI5_SMOKE_TIMEOUT=35`` or higher so ~25 s of IPC fits the capture window.
- ``PI5_EXPECT_TEST_HARD_REALTIME_SMOKE=1`` / ``PI5_EXPECT_TEST_HARD_REALTIME_IPC=1`` — serial pass
  requires the ``rt-1`` harness markers; use with ``PI5_CMDLINE_MODE=test-hard-realtime-smoke`` or
  ``…-ipc``. Suggest ``PI5_SMOKE_TIMEOUT=120`` (script raises toward 120s when unset lower).
- ``PI5_EXPECT_TEST_IRQ_LATENCY=1`` — serial pass requires ``irq-latency: VERDICT=COMPLETE`` (RT-3a);
  use with ``PI5_CMDLINE_MODE=test-irq-latency``. Suggest ``PI5_SMOKE_TIMEOUT=120`` (512 samples ×
  50 ms sleep cadence + boot).
- ``PI5_DEVBOARD_RESET=1`` — after flash, run ``devboard off`` / ``on`` before UART capture (helps
  one-shot bare-metal banners).
- ``PI5_SKIP_SERIAL=1`` — after writing the kernel and ``cmdline.txt`` (when ``PI5_CMDLINE_MODE`` is
  set), **do not** run UART capture or serial pass checks; exit once the remote flash script succeeds.
  Use with ``just flash <mode>`` for a fast build/flash/cmdline-only loop.
- When **not** mirroring: if the **other** standard slot (``kernel_2712.img`` / ``kernel8.img``) still exists
  with a **different** sha256 than the flashed image, the rite prints a **WARNING** (e.g. Linux left in sibling
  slot while firmware loads the primary target).
"""

from __future__ import annotations


import os
import re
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
    check_pi5_test_hard_realtime_ipc,
    check_pi5_test_hard_realtime_smoke,
    check_pi5_test_ipc,
    check_pi5_test_irq_latency,
    dual_baud_wanted,
    find_objcopy,
    maybe_build_rpi5,
    parse_ssh_opts,
    pi5_rt_diagnostic_excerpt,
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
    ssh_extra = parse_ssh_opts(os.environ.get("PI5_SSH_OPTS", ""))
    skip_flash = os.environ.get("PI5_SKIP_FLASH") == "1"
    skip_serial = os.environ.get("PI5_SKIP_SERIAL") == "1"
    expect_ipc = os.environ.get("PI5_EXPECT_TEST_IPC") == "1"
    expect_rt_smoke = os.environ.get("PI5_EXPECT_TEST_HARD_REALTIME_SMOKE") == "1"
    expect_rt_ipc = os.environ.get("PI5_EXPECT_TEST_HARD_REALTIME_IPC") == "1"
    expect_irq_latency = os.environ.get("PI5_EXPECT_TEST_IRQ_LATENCY") == "1"
    cmdline_mode = os.environ.get("PI5_CMDLINE_MODE", "").strip()
    cmdline_minimal_bm = (
        os.environ.get("PI5_CMDLINE_MINIMAL_BARE_METAL", "").strip() == "1"
    )
    strip_cmdline_mode = os.environ.get("PI5_STRIP_CMDLINE_MODE", "").strip() == "1"
    timeout = float(os.environ.get("PI5_SMOKE_TIMEOUT", "45"))
    if expect_ipc and timeout < 35.0:
        print(
            f"pi5-full-rite: PI5_EXPECT_TEST_IPC: raising capture timeout from {timeout}s to 35s",
            file=sys.stderr,
        )
        timeout = 35.0
    if (expect_rt_smoke or expect_rt_ipc) and timeout < 120.0:
        print(
            f"pi5-full-rite: hard-realtime expect: raising capture timeout from {timeout}s to 120s",
            file=sys.stderr,
        )
        timeout = 120.0
    if expect_irq_latency and timeout < 120.0:
        print(
            f"pi5-full-rite: irq-latency expect: raising capture timeout from {timeout}s to 120s",
            file=sys.stderr,
        )
        timeout = 120.0
    if cmdline_mode and not re.fullmatch(r"[a-z0-9-]{1,48}", cmdline_mode):
        print(
            "pi5-full-rite: PI5_CMDLINE_MODE must be 1..48 chars [a-z0-9-] "
            f"(unsafe or invalid: {cmdline_mode!r})",
            file=sys.stderr,
        )
        return 1
    if cmdline_minimal_bm and not cmdline_mode:
        print(
            "pi5-full-rite: PI5_CMDLINE_MINIMAL_BARE_METAL=1 requires PI5_CMDLINE_MODE",
            file=sys.stderr,
        )
        return 1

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

        if expect_ipc and not cmdline_mode:
            print(
                "pi5-full-rite: PI5_EXPECT_TEST_IPC without PI5_CMDLINE_MODE — "
                "ensure FAT cmdline.txt already delivers mode=test-ipc (or set PI5_CMDLINE_MODE)",
                file=sys.stderr,
            )
        if expect_rt_smoke and not cmdline_mode:
            print(
                "pi5-full-rite: PI5_EXPECT_TEST_HARD_REALTIME_SMOKE without PI5_CMDLINE_MODE — "
                "ensure cmdline.txt delivers mode=test-hard-realtime-smoke (or set PI5_CMDLINE_MODE)",
                file=sys.stderr,
            )
        if expect_rt_ipc and not cmdline_mode:
            print(
                "pi5-full-rite: PI5_EXPECT_TEST_HARD_REALTIME_IPC without PI5_CMDLINE_MODE — "
                "ensure cmdline.txt delivers mode=test-hard-realtime-ipc (or set PI5_CMDLINE_MODE)",
                file=sys.stderr,
            )
        if expect_irq_latency and not cmdline_mode:
            print(
                "pi5-full-rite: PI5_EXPECT_TEST_IRQ_LATENCY without PI5_CMDLINE_MODE — "
                "ensure cmdline.txt delivers mode=test-irq-latency (or set PI5_CMDLINE_MODE)",
                file=sys.stderr,
            )

        q_boot = shlex.quote(boot_part)
        q_img = shlex.quote(remote_img)
        q_exp = shlex.quote(expected_sha)
        q_cmdline = shlex.quote(cmdline_mode)
        strip_flag = "1" if strip_cmdline_mode else "0"
        mir_flag = "1" if mirror_std else "0"
        minimal_flag = "1" if cmdline_minimal_bm else "0"
        force_k8 = os.environ.get("PI5_FORCE_KERNEL8") == "1"
        fk8_flag = "1" if force_k8 else "0"
        remote_script = f"""set -euo pipefail
BOOT_DEV={q_boot}
MP=/mnt/temporis_pi5_rite
REMOTE_IMG={q_img}
EXPECTED_SHA256={q_exp}
MIRROR_PI5={mir_flag}
PI5_FORCE_KERNEL8={fk8_flag}
PI5_CMDLINE_MODE_VAL={q_cmdline}
PI5_STRIP_CMDLINE_MODE_FLAG={strip_flag}
PI5_CMDLINE_MINIMAL_BARE_METAL_FLAG={minimal_flag}
echo "pi5-full-rite[remote]: BOOT_DEV=$BOOT_DEV REMOTE_IMG=$REMOTE_IMG MIRROR_PI5=$MIRROR_PI5 PI5_FORCE_KERNEL8=$PI5_FORCE_KERNEL8 PI5_CMDLINE_MODE_VAL_len=${{#PI5_CMDLINE_MODE_VAL}} strip_mode=${{PI5_STRIP_CMDLINE_MODE_FLAG}} minimal_bm=${{PI5_CMDLINE_MINIMAL_BARE_METAL_FLAG}}"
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

if [[ -n "$PI5_CMDLINE_MODE_VAL" ]] && [[ "$PI5_CMDLINE_MINIMAL_BARE_METAL_FLAG" == "1" ]]; then
  CL="$MP/cmdline.txt"
  printf 'console=serial0,115200 mode=%s\\n' "$PI5_CMDLINE_MODE_VAL" > "$CL"
  sync
  echo "pi5-full-rite[remote]: cmdline.txt minimal bare-metal (console=serial0,115200 mode=…)"
  prev=""
  while IFS= read -r line || [[ -n "$line" ]]; do prev+="$line "; done < "$CL"
  echo "${prev:0:320}"
elif [[ -n "$PI5_CMDLINE_MODE_VAL" ]]; then
  CL="$MP/cmdline.txt"
  old=""
  if [[ -f "$CL" ]]; then
    while IFS= read -r line || [[ -n "$line" ]]; do
      old+="$line "
    done < "$CL"
  fi
  cleaned=""
  for token in $old; do
    if [[ "$token" == mode=* ]]; then
      continue
    fi
    cleaned+="$token "
  done
  trimmed="${cleaned#"${cleaned%%[![:space:]]*}"}"
  trimmed="${trimmed%"${trimmed##*[![:space:]]}"}"
  if [[ -n "$trimmed" ]]; then
    printf '%s mode=%s' "$trimmed" "$PI5_CMDLINE_MODE_VAL" > "$CL"
  else
    printf 'mode=%s' "$PI5_CMDLINE_MODE_VAL" > "$CL"
  fi
  echo >> "$CL"
  sync
  echo "pi5-full-rite[remote]: cmdline.txt merged (mode= from PI5_CMDLINE_MODE)"
  prev=""
  while IFS= read -r line || [[ -n "$line" ]]; do prev+="$line "; done < "$CL"
  echo "${prev:0:320}"
elif [[ "$PI5_STRIP_CMDLINE_MODE_FLAG" == "1" ]]; then
  CL="$MP/cmdline.txt"
  old=""
  if [[ -f "$CL" ]]; then
    while IFS= read -r line || [[ -n "$line" ]]; do
      old+="$line "
    done < "$CL"
  fi
  cleaned=""
  for token in $old; do
    if [[ "$token" == mode=* ]]; then
      continue
    fi
    cleaned+="$token "
  done
  trimmed="${cleaned#"${cleaned%%[![:space:]]*}"}"
  trimmed="${trimmed%"${trimmed##*[![:space:]]}"}"
  if [[ -n "$trimmed" ]]; then
    printf '%s' "$trimmed" > "$CL"
  else
    : > "$CL"
  fi
  echo >> "$CL"
  sync
  echo "pi5-full-rite[remote]: cmdline.txt stripped all mode= tokens (PI5_STRIP_CMDLINE_MODE)"
  prev=""
  while IFS= read -r line || [[ -n "$line" ]]; do prev+="$line "; done < "$CL"
  echo "${prev:0:320}"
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

echo "pi5-full-rite[scroll-evidence]: paste with serial capture into Tabularium (pi-2 / ipc-pi5)"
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
echo "pi5-full-rite[scroll-evidence]: cmdline.txt (FAT → firmware bootargs; first 400 bytes):"
if [[ -f "$MP/cmdline.txt" ]]; then head -c 400 "$MP/cmdline.txt"; echo; else echo "(no cmdline.txt)"; fi
echo "pi5-full-rite[scroll-evidence]: compare sha256_each_kernel_img — mismatched sibling + WARNING above means two different kernels on FAT (meeting pi-2 / Ferrum)"
umount "$MP"
rmdir "$MP" 2>/dev/null || true
"""
        if skip_serial:
            remote_script += """
devboard on
sync
sleep 1
echo "pi5-full-rite[remote]: PI5_SKIP_SERIAL=1 — kernel + cmdline done; UART capture skipped"
"""
            serial_ssh_timeout = 120.0
        else:
            t_cap = max(1, int(timeout + 0.999))
            q_serial = shlex.quote(serial_path)
            dual = dual_baud_wanted()
            devboard_reset_capture = os.environ.get("PI5_DEVBOARD_RESET") == "1"
            reset_before_cat = ""
            if devboard_reset_capture:
                reset_before_cat = """
command -v devboard >/dev/null && { devboard off >/dev/null 2>&1; sleep 3; devboard on >/dev/null 2>&1; sleep 4; } || true
echo "pi5-full-rite[remote]: PI5_DEVBOARD_RESET cold cycle before serial capture"
"""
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
{reset_before_cat}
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

        if skip_serial:
            print(
                "pi5-full-rite: ok — kernel + cmdline on FAT "
                "(PI5_SKIP_SERIAL=1: no UART capture). "
                "Serial smoke: `just test-pi5` or set PI5_EXPECT_* for scripts/pi5-smoke.py",
                file=sys.stderr,
            )
            return 0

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
    elif expect_rt_smoke:
        err = check_pi5_test_hard_realtime_smoke(text)
    elif expect_rt_ipc:
        err = check_pi5_test_hard_realtime_ipc(text)
    elif expect_irq_latency:
        err = check_pi5_test_irq_latency(text)
    elif expect_ipc:
        err = check_pi5_test_ipc(text)
    else:
        err = check_pi5_banner(text)
    if err is not None:
        print(f"pi5-full-rite: {err}", file=sys.stderr)
        if expect_rt_smoke or expect_rt_ipc:
            print(pi5_rt_diagnostic_excerpt(text), file=sys.stderr)
        elif expect_irq_latency:
            print(pi5_rt_diagnostic_excerpt(text), file=sys.stderr)
        else:
            print(text[-4000:], file=sys.stderr)
        return 1

    phase = "flash + " if not skip_flash else ""
    if c_probe:
        ok_tail = "C probe `it works` on serial"
    elif ferrum:
        ok_tail = "Ferrum `!` on serial (pi-c)"
    elif rust_probe:
        ok_tail = "pi5 probe line on serial"
    elif expect_rt_smoke:
        ok_tail = "test-hard-realtime-smoke harness on serial (Pi 5)"
    elif expect_rt_ipc:
        ok_tail = "test-hard-realtime-ipc harness on serial (Pi 5)"
    elif expect_irq_latency:
        ok_tail = "test-irq-latency harness on serial (Pi 5, RT-3a)"
    elif expect_ipc:
        ok_tail = "test-ipc IPC route lines on serial (Pi 5)"
    else:
        ok_tail = "boot banner + EL1 + Board: rpi5"
    print(f"pi5-full-rite: ok ({phase}{ok_tail})")
    meeting = (
        "rtos/meetings/rt-1-metrics-and-claims"
        if (expect_rt_smoke or expect_rt_ipc)
        else (
            "rtos/meetings/rt-3a-latency"
            if expect_irq_latency
            else ("rtos/meetings/ipc-pi5" if expect_ipc else "rtos/meetings/pi-2")
        )
    )
    print(
        f"pi5-full-rite: Ferrum — paste **raw serial** (+ scroll-evidence) into Tabularium {meeting}",
        file=sys.stderr,
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
