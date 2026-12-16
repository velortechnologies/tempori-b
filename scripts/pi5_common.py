"""Shared Pi 5 lab helpers: serial checks, SSH capture, optional rpi5 build."""

from __future__ import annotations

import hashlib
import os
import re
import select
import shlex
import shutil
import subprocess
import termios
from pathlib import Path

from qemu_common import repo_root


def check_common(text: str) -> str | None:
    if "temporis stage0: boot OK" not in text:
        return "missing boot banner"
    if not re.search(r"CurrentEL=1\b", text):
        return "missing EL1 CurrentEL line"
    return None


def check_pi5_banner(text: str) -> str | None:
    if err := check_common(text):
        return err
    if "Board: rpi5" not in text:
        return "expected 'Board: rpi5' (kernel not built with RTOS_BOARD=rpi5?)"
    return None


USERMODE1_MARKER = "[usermode-1] /sbin/init: located, valid ELF"


def check_pi5_usermode1(text: str) -> str | None:
    """Lab gate when Pi firmware supplies a DT initrd + ``mode=regular`` (``rtos/meetings/usermode-1``)."""
    if err := check_pi5_banner(text):
        return err
    if USERMODE1_MARKER not in text:
        return f"usermode-1: missing {USERMODE1_MARKER!r} (initrd + ustar /sbin/init on wire?)"
    if "usermode-1: panic" in text:
        return "usermode-1: unexpected panic line on serial"
    return None


# First line of `figlet -f speed Nucleus paratus` — must stay aligned with
# ``kernel/res/nucleus_banner.txt`` / ``qemu-smoke.check_regular``.
_REGULAR_BANNER_MARK = "_____   __            ______"


def pi5_rt_diagnostic_excerpt(text: str, *, tail_bytes: int = 4000) -> str:
    """Return the RT/GIC witness lines plus the serial tail for failed Pi5 rites."""
    markers = (
        "temporis stage0: boot OK",
        "Board:",
        "CurrentEL=",
        "temporis stage0: gic:",
        "temporis stage0: arch-timer-post-rearm",
        "temporis: rt-cntp phase=",
        "rt: phase=",
        "rt: summary phase=",
        "real_timer_irq_fiq_count=",
        "VERDICT:",
        "NOT_AUTHORITATIVE_INTERRUPTS_DISABLED",
        "irq-latency:",
    )
    lines = [line for line in text.splitlines() if any(m in line for m in markers)]
    if len(lines) > 120:
        lines = lines[:60] + ["..."] + lines[-60:]
    excerpt = "\n".join(lines).strip()
    tail = text[-tail_bytes:].strip()
    if excerpt and tail:
        return f"--- extracted Pi5 RT diagnostic lines ---\n{excerpt}\n--- serial tail ---\n{tail}"
    if excerpt:
        return f"--- extracted Pi5 RT diagnostic lines ---\n{excerpt}"
    return tail


def _ipc_route_line_count(text: str) -> int:
    # Timestamped: `[secs.micros] TASK: sender -> receiver: seq`
    return len(
        re.findall(
            r"^\[[^\]]+\] \d+: \d+ -> \d+: \d+\r?\n",
            text,
            flags=re.MULTILINE,
        )
    )


def check_pi5_test_hard_realtime_smoke(text: str) -> str | None:
    """Lab gate for ``mode=test-hard-realtime-smoke`` (`rt-1-metrics-and-claims` harness)."""
    if err := check_pi5_banner(text):
        return err
    if "temporis stage0: gic:" not in text:
        return "test-hard-realtime-smoke: missing GIC diagnostic line"
    if "temporis stage0: arch-timer-post-rearm" not in text:
        return "test-hard-realtime-smoke: missing post-rearm CNTP diagnostic line"
    if "temporis: rt-cntp phase=idle" not in text:
        return "test-hard-realtime-smoke: missing idle phase CNTP diagnostic line"
    if "temporis: rt-cntp phase=yield-storm" not in text:
        return "test-hard-realtime-smoke: missing yield-storm phase CNTP diagnostic line"
    if _REGULAR_BANNER_MARK in text:
        return "test-hard-realtime-smoke: unexpected regular-mode ASCII banner"
    if "] 0: ready" not in text:
        return "test-hard-realtime-smoke: missing scheduler ready line (] 0: ready)"
    if "rt: sleeper suites complete" not in text:
        return "test-hard-realtime-smoke: missing harness completion line"
    if "rt: summary phase=idle" not in text:
        return "test-hard-realtime-smoke: missing idle summary"
    if "rt: summary phase=yield-storm" not in text:
        return "test-hard-realtime-smoke: missing yield-storm summary"
    if "real_timer_irq_fiq_count=" not in text:
        return "test-hard-realtime-smoke: missing real_timer_irq_fiq_count (rt-1 interrupt proof)"
    if "NOT_AUTHORITATIVE_INTERRUPTS_DISABLED" in text:
        return "test-hard-realtime-smoke: timer IRQ/FIQ not delivered (see real_timer_irq_fiq_count=0)"
    if "VERDICT:" not in text:
        return "test-hard-realtime-smoke: missing VERDICT line"
    return None


def check_pi5_test_hard_realtime_ipc(text: str) -> str | None:
    """Lab gate for ``mode=test-hard-realtime-ipc`` (IPC handoff latency harness)."""
    if err := check_pi5_banner(text):
        return err
    if "temporis stage0: gic:" not in text:
        return "test-hard-realtime-ipc: missing GIC diagnostic line"
    if "temporis stage0: arch-timer-post-rearm" not in text:
        return "test-hard-realtime-ipc: missing post-rearm CNTP diagnostic line"
    if "temporis: rt-cntp phase=ipc-handoff" not in text:
        return "test-hard-realtime-ipc: missing ipc phase CNTP diagnostic line"
    if _REGULAR_BANNER_MARK in text:
        return "test-hard-realtime-ipc: unexpected regular-mode ASCII banner"
    if "] 0: ready" not in text:
        return "test-hard-realtime-ipc: missing scheduler ready line (] 0: ready)"
    if "rt: summary phase=ipc-handoff" not in text:
        return "test-hard-realtime-ipc: missing ipc-handoff summary"
    if "rt: ipc receiver finished" not in text:
        return "test-hard-realtime-ipc: missing receiver completion line"
    if "real_timer_irq_fiq_count=" not in text:
        return "test-hard-realtime-ipc: missing real_timer_irq_fiq_count (rt-1 interrupt proof)"
    if "NOT_AUTHORITATIVE_INTERRUPTS_DISABLED" in text:
        return "test-hard-realtime-ipc: timer IRQ/FIQ not delivered (see real_timer_irq_fiq_count=0)"
    if "VERDICT:" not in text:
        return "test-hard-realtime-ipc: missing VERDICT line"
    return None


def check_pi5_test_irq_latency(text: str) -> str | None:
    """Lab gate for ``mode=test-irq-latency`` (RT-3 / RT-3a silicon evidence)."""
    if err := check_pi5_banner(text):
        return err
    if _REGULAR_BANNER_MARK in text:
        return "test-irq-latency: unexpected regular-mode ASCII banner (wrong mode?)"
    if "irq-latency: VERDICT=COMPLETE" not in text:
        return "test-irq-latency: missing irq-latency: VERDICT=COMPLETE"
    if "irq-latency: samples=" not in text:
        return "test-irq-latency: missing irq-latency: samples= line"
    if "irq-latency: delivery_ticks" not in text:
        return "test-irq-latency: missing irq-latency: delivery_ticks summary"
    if "irq-latency: wake_to_thread_ticks" not in text:
        return "test-irq-latency: missing irq-latency: wake_to_thread_ticks summary"
    return None


def check_pi5_test_ipc(text: str) -> str | None:
    """Lab gate for ``mode=test-ipc`` on Pi 5 serial (meeting ``ipc-pi5`` / Ferrum).

    Minimum route-line count defaults to **20** (~20 s of B's 1 s sleep); override with
    ``PI5_TEST_IPC_MIN_LINES`` for shorter smoke.
    """
    if err := check_common(text):
        return err
    if "Board: rpi5" not in text:
        return "test-ipc: expected 'Board: rpi5' (kernel not built with RTOS_BOARD=rpi5?)"
    if _REGULAR_BANNER_MARK in text:
        return "test-ipc: unexpected regular-mode ASCII banner (wrong mode?)"
    if "ipc: A start" not in text:
        return "test-ipc: missing ipc thread banner (A)"
    # B banner can race another line on the wire; capture sometimes shows `pc: B start` (leading `i` lost).
    if "ipc: B start" not in text and "pc: B start" not in text:
        return "test-ipc: missing ipc thread banner (B)"
    raw = os.environ.get("PI5_TEST_IPC_MIN_LINES", "20").strip()
    try:
        min_lines = int(raw, 10)
    except ValueError:
        return f"test-ipc: invalid PI5_TEST_IPC_MIN_LINES={raw!r}"
    if min_lines < 1:
        return "test-ipc: PI5_TEST_IPC_MIN_LINES must be >= 1"
    n = _ipc_route_line_count(text)
    if n < min_lines:
        return (
            f"test-ipc: expected at least {min_lines} "
            f"'sender -> receiver: n' lines, got {n}"
        )
    return None


def check_pi5_probe(text: str) -> str | None:
    if "temporis pi5 probe: alive" not in text:
        return "missing probe line (image must be built with --features pi5-probe / PI5_PROBE_BUILD=1)"
    return None


def check_pi5_c_probe(text: str) -> str | None:
    """Archived minimal C probe (`experiments/pi-c-probe/probe.img`) — meeting ``pi-c``."""
    if "it works" not in text:
        return "missing C probe text `it works` (PI5_IMG + PI5_EXPECT_C_PROBE=1)"
    return None


def check_pi5_early_wire(text: str) -> str | None:
    """Legacy: asm used to print ``012!34`` after relocate (pi-c). Removed from kernel; use only with old images."""
    marker = "Kernel relocated to 0x80000"
    if marker in text:
        tail = text.split(marker, 1)[-1][:12000]
    else:
        tail = text[:16000]
    # Lab UART may splice guest bytes into the firmware line (`…0x8000012!34…`); allow optional `0`.
    if not re.search(r"0?12!34", tail):
        return "missing early-wire sequence 012!34 (or 12!34 after relocate splice; meeting pi-c)"
    return None


def check_pi5_ferrum_bang(text: str) -> str | None:
    """``PI5_EXPECT_FERRUM_BANG``: dual-baud capture rite; pass = same banner check as normal boot."""
    return check_pi5_banner(text)


_SHA256_RE = re.compile(r"^[0-9a-f]{64}$")


def sha256_hex_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def remote_sha256_hex(host: str, remote_path: str, ssh_extra: list[str]) -> str:
    q = shlex.quote(remote_path)
    script = f"set -euo pipefail\nsha256sum {q} | awk '{{print $1}}'\n"
    r = ssh_bash(host, script, ssh_extra, timeout=120.0)
    if r.returncode != 0:
        err = r.stderr.decode("utf-8", errors="replace").strip()
        raise OSError(f"remote sha256sum failed (exit {r.returncode}): {err}")
    out = r.stdout.decode("utf-8", errors="replace").strip()
    if not _SHA256_RE.fullmatch(out):
        raise OSError(f"remote sha256sum returned unexpected output: {out!r}")
    return out


def _termios_baud(baud: int) -> int:
    if baud == 9600:
        return termios.B9600
    if baud == 115200:
        return termios.B115200
    raise ValueError(f"unsupported serial baud {baud} (use 9600 or 115200)")


def configure_serial(fd: int, baud: int = 115200) -> None:
    speed = _termios_baud(baud)
    attrs = termios.tcgetattr(fd)
    attrs[0] = 0  # iflag
    attrs[1] = 0  # oflag
    attrs[2] = termios.CS8 | termios.CREAD | termios.CLOCAL
    attrs[3] = 0  # lflag
    attrs[6][termios.VMIN] = 0
    attrs[6][termios.VTIME] = 0
    termios.cfsetispeed(attrs, speed)
    termios.cfsetospeed(attrs, speed)
    termios.tcsetattr(fd, termios.TCSANOW, attrs)


def dual_baud_wanted() -> bool:
    """Ferrum gate: wrong UART clock → right bytes, wrong baud looks like silence.

    Default **on** when probe pass is expected (``PI5_EXPECT_PROBE`` / ``PI5_PROBE_BUILD``).
    Override with ``PI5_DUAL_BAUD=0`` or ``PI5_DUAL_BAUD=1``.
    """
    explicit = os.environ.get("PI5_DUAL_BAUD", "").strip()
    if explicit == "1":
        return True
    if explicit == "0":
        return False
    # Long single-boot IPC capture: dual baud halves the listen window per rate.
    if os.environ.get("PI5_EXPECT_TEST_IPC") == "1":
        return False
    if os.environ.get("PI5_EXPECT_TEST_HARD_REALTIME_SMOKE") == "1":
        return False
    if os.environ.get("PI5_EXPECT_TEST_HARD_REALTIME_IPC") == "1":
        return False
    if os.environ.get("PI5_EXPECT_TEST_IRQ_LATENCY") == "1":
        return False
    return (
        os.environ.get("PI5_EXPECT_PROBE") == "1"
        or os.environ.get("PI5_PROBE_BUILD") == "1"
        or os.environ.get("PI5_EXPECT_C_PROBE") == "1"
        or os.environ.get("PI5_EXPECT_FERRUM_BANG") == "1"
    )


def read_serial_local(path: str, total_timeout: float, baud: int = 115200) -> str:
    fd = os.open(path, os.O_RDWR | os.O_NOCTTY)
    try:
        configure_serial(fd, baud)
        chunks: list[bytes] = []
        remaining = total_timeout
        while remaining > 0:
            r, _, _ = select.select([fd], [], [], min(remaining, 0.5))
            if fd in r:
                data = os.read(fd, 4096)
                if data:
                    chunks.append(data)
            remaining -= 0.5
        return b"".join(chunks).decode("utf-8", errors="replace")
    finally:
        os.close(fd)


def read_serial_local_dual_baud(path: str, total_timeout: float) -> str:
    """Two passes at 115200 then 9600 (no devboard): useful when the guest repeats TX (probe)."""
    a = read_serial_local(path, total_timeout, 115200)
    b = read_serial_local(path, total_timeout, 9600)
    return (
        "=== pi5 serial capture baud=115200 ===\n"
        + a
        + "\n=== pi5 serial capture baud=9600 ===\n"
        + b
    )


def _stty_baud_arg(baud: int) -> str:
    if baud not in (9600, 115200):
        raise ValueError(f"unsupported serial baud {baud} (use 9600 or 115200)")
    return str(baud)


def read_serial_remote_after_devboard_reset(
    host: str,
    remote_dev: str,
    total_timeout: float,
    ssh_extra: list[str],
    baud: int = 115200,
) -> str:
    """Power-cycle via ``devboard`` (if present) then capture serial — use when the board already
    booted and stage0 prints only once (Regular mode is silent after banner).
    """
    t = max(1, int(total_timeout + 0.999))
    qdev = shlex.quote(remote_dev)
    rate = _stty_baud_arg(baud)
    remote_cmd = (
        "set +e; "
        "if command -v devboard >/dev/null 2>&1; then "
        "devboard off >/dev/null 2>&1; sleep 2; devboard on >/dev/null 2>&1; sleep 3; "
        "else echo 'pi5: devboard not found; capture without power cycle' 1>&2; fi; "
        f"stty -F {qdev} {rate} raw -echo 2>/dev/null || true; "
        f"timeout {t} cat {qdev}; "
        "ec=$?; "
        "[[ $ec -eq 0 || $ec -eq 124 ]]; exit $?"
    )
    ssh_base = [
        "ssh",
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=15",
        host,
        remote_cmd,
    ]
    cmd = ssh_base[:1] + ssh_extra + ssh_base[1:]
    proc = subprocess.run(
        cmd,
        capture_output=True,
        timeout=float(t + 120),
    )
    if proc.returncode != 0:
        err = proc.stderr.decode("utf-8", errors="replace").strip()
        msg = f"ssh remote capture+reset failed (exit {proc.returncode})"
        if err:
            msg = f"{msg}: {err}"
        raise OSError(msg)
    return proc.stdout.decode("utf-8", errors="replace")


def read_serial_remote(
    host: str,
    remote_dev: str,
    total_timeout: float,
    ssh_extra: list[str],
    baud: int = 115200,
) -> str:
    """Run ``stty`` + ``timeout`` + ``cat`` on the management host (Linux)."""
    t = max(1, int(total_timeout + 0.999))
    qdev = shlex.quote(remote_dev)
    rate = _stty_baud_arg(baud)
    remote_cmd = (
        f"stty -F {qdev} {rate} raw -echo 2>/dev/null || true; "
        f"timeout {t} cat {qdev}"
    )
    ssh_base = [
        "ssh",
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=15",
        host,
        remote_cmd,
    ]
    cmd = ssh_base[:1] + ssh_extra + ssh_base[1:]
    proc = subprocess.run(
        cmd,
        capture_output=True,
        timeout=float(t + 90),
    )
    if proc.returncode not in (0, 124):
        err = proc.stderr.decode("utf-8", errors="replace").strip()
        msg = f"ssh remote capture failed (exit {proc.returncode})"
        if err:
            msg = f"{msg}: {err}"
        raise OSError(msg)
    return proc.stdout.decode("utf-8", errors="replace")


def read_serial_remote_dual_baud_sequential(
    host: str, remote_dev: str, total_timeout: float, ssh_extra: list[str]
) -> str:
    """Same power state: 115200 then 9600. Fits **pi5-probe** (repeated line) when the board is
    already running; one-shot banners need ``read_serial_remote_dual_baud_devboard`` instead.
    """
    t = max(1, int(total_timeout + 0.999))
    qdev = shlex.quote(remote_dev)
    remote_cmd = (
        "set +e; "
        "echo '=== pi5 serial capture baud=115200 ==='; "
        f"stty -F {qdev} 115200 raw -echo 2>/dev/null || true; "
        f"timeout {t} cat {qdev}; "
        "echo '=== pi5 serial capture baud=9600 ==='; "
        f"stty -F {qdev} 9600 raw -echo 2>/dev/null || true; "
        f"timeout {t} cat {qdev}; "
        "ec=$?; "
        "[[ $ec -eq 0 || $ec -eq 124 ]]; exit $?"
    )
    ssh_base = [
        "ssh",
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=15",
        host,
        remote_cmd,
    ]
    cmd = ssh_base[:1] + ssh_extra + ssh_base[1:]
    proc = subprocess.run(
        cmd,
        capture_output=True,
        timeout=float(t * 2 + 90),
    )
    if proc.returncode not in (0, 124):
        err = proc.stderr.decode("utf-8", errors="replace").strip()
        msg = f"ssh remote dual capture failed (exit {proc.returncode})"
        if err:
            msg = f"{msg}: {err}"
        raise OSError(msg)
    return proc.stdout.decode("utf-8", errors="replace")


def read_serial_remote_dual_baud_one_reset(
    host: str, remote_dev: str, total_timeout: float, ssh_extra: list[str]
) -> str:
    """One ``devboard`` cycle, then full listen window per baud (probe spam path)."""
    t = max(1, int(total_timeout + 0.999))
    qdev = shlex.quote(remote_dev)
    remote_cmd = (
        "set +e; "
        "if command -v devboard >/dev/null 2>&1; then "
        "devboard off >/dev/null 2>&1; sleep 2; devboard on >/dev/null 2>&1; sleep 3; "
        "else echo 'pi5: devboard not found; capture without power cycle' 1>&2; fi; "
        "echo '=== pi5 serial capture baud=115200 ==='; "
        f"stty -F {qdev} 115200 raw -echo 2>/dev/null || true; "
        f"timeout {t} cat {qdev}; "
        "echo '=== pi5 serial capture baud=9600 ==='; "
        f"stty -F {qdev} 9600 raw -echo 2>/dev/null || true; "
        f"timeout {t} cat {qdev}; "
        "ec=$?; "
        "[[ $ec -eq 0 || $ec -eq 124 ]]; exit $?"
    )
    ssh_base = [
        "ssh",
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=15",
        host,
        remote_cmd,
    ]
    cmd = ssh_base[:1] + ssh_extra + ssh_base[1:]
    proc = subprocess.run(
        cmd,
        capture_output=True,
        timeout=float(t * 2 + 120),
    )
    if proc.returncode != 0:
        err = proc.stderr.decode("utf-8", errors="replace").strip()
        msg = f"ssh remote capture+reset dual failed (exit {proc.returncode})"
        if err:
            msg = f"{msg}: {err}"
        raise OSError(msg)
    return proc.stdout.decode("utf-8", errors="replace")


def read_serial_remote_dual_baud_devboard(
    host: str, remote_dev: str, total_timeout: float, ssh_extra: list[str]
) -> str:
    """Two boots: reset + cat @115200, then reset + cat @9600 (Ferrum / one-shot banner safe)."""
    first = read_serial_remote_after_devboard_reset(
        host, remote_dev, total_timeout, ssh_extra, baud=115200
    )
    second = read_serial_remote_after_devboard_reset(
        host, remote_dev, total_timeout, ssh_extra, baud=9600
    )
    return (
        "=== pi5 serial capture baud=115200 (after devboard reset) ===\n"
        + first
        + "\n=== pi5 serial capture baud=9600 (after devboard reset) ===\n"
        + second
    )


def capture_pi5_serial(
    host: str | None,
    serial_path: str,
    timeout: float,
    ssh_extra: list[str],
    *,
    remote: bool,
    devboard_reset: bool,
    dual_baud: bool,
    probe_repeated_tx: bool,
) -> str:
    """Lab rite entry: local vs SSH, optional dual baud (meeting ``pi-2`` / Ferrum gate)."""
    if not dual_baud:
        if remote:
            if devboard_reset:
                return read_serial_remote_after_devboard_reset(
                    host or "", serial_path, timeout, ssh_extra
                )
            return read_serial_remote(host or "", serial_path, timeout, ssh_extra)
        if devboard_reset:
            raise OSError(
                "pi5: PI5_DEVBOARD_RESET requires PI5_HOST (devboard lives on the management host)"
            )
        return read_serial_local(serial_path, timeout)

    if remote:
        if devboard_reset:
            if probe_repeated_tx:
                return read_serial_remote_dual_baud_one_reset(
                    host or "", serial_path, timeout, ssh_extra
                )
            return read_serial_remote_dual_baud_devboard(
                host or "", serial_path, timeout, ssh_extra
            )
        return read_serial_remote_dual_baud_sequential(
            host or "", serial_path, timeout, ssh_extra
        )

    if devboard_reset:
        raise OSError(
            "pi5: PI5_DUAL_BAUD with PI5_DEVBOARD_RESET requires PI5_HOST "
            "(use sequential dual on local: read_serial_local_dual_baud)"
        )
    return read_serial_local_dual_baud(serial_path, timeout)


def parse_ssh_opts(raw: str) -> list[str]:
    return [x for x in raw.split() if x]


def maybe_build_rpi5(root: Path) -> None:
    if os.environ.get("PI5_NO_BUILD") == "1":
        return
    env = os.environ.copy()
    env["RTOS_BOARD"] = "rpi5"
    cmd = [
        "cargo",
        "build",
        "-p",
        "kernel",
        "--target",
        "aarch64-unknown-none-softfloat",
    ]
    if (
        os.environ.get("PI5_RELEASE") == "1"
        or os.environ.get("RTOS_KERNEL_RELEASE") == "1"
    ):
        cmd.append("--release")
    if os.environ.get("PI5_PROBE_BUILD") == "1":
        cmd.extend(["--features", "pi5-probe"])
    elif (env.get("PI5_CMDLINE_MODE", "").strip().startswith("test-hard-realtime")
          or env.get("PI5_EXPECT_TEST_HARD_REALTIME_SMOKE") == "1"
          or env.get("PI5_EXPECT_TEST_HARD_REALTIME_IPC") == "1"):
        cmd.extend(["--features", "rt-bench"])
    subprocess.run(cmd, cwd=root, check=True, env=env)


def ssh_bash(
    host: str,
    script: str,
    ssh_extra: list[str],
    *,
    timeout: float = 300.0,
) -> subprocess.CompletedProcess[bytes]:
    cmd = [
        "ssh",
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=15",
        *ssh_extra,
        host,
        "bash",
        "-s",
    ]
    return subprocess.run(
        cmd,
        input=script.encode("utf-8"),
        capture_output=True,
        timeout=timeout,
    )


def find_objcopy() -> str:
    if env := os.environ.get("OBJCOPY"):
        if shutil.which(env) or Path(env).is_file():
            return env

    for name in ("llvm-objcopy", "rust-objcopy", "aarch64-linux-gnu-objcopy"):
        p = shutil.which(name)
        if p:
            return p
    try:
        sysroot = subprocess.run(
            ["rustc", "--print", "sysroot"],
            capture_output=True,
            text=True,
            check=True,
        ).stdout.strip()
        triple = subprocess.run(
            ["rustc", "-vV"],
            capture_output=True,
            text=True,
            check=True,
        ).stdout
        host_triple = ""
        for line in triple.splitlines():
            if line.startswith("host: "):
                host_triple = line.split(":", 1)[1].strip()
                break
        if host_triple:
            candidate = Path(sysroot) / "lib" / "rustlib" / host_triple / "bin" / "llvm-objcopy"
            if candidate.is_file():
                return str(candidate)
    except (subprocess.CalledProcessError, OSError):
        pass
    raise FileNotFoundError(
        "no objcopy found (install llvm-objcopy or set OBJCOPY=... to strip ELF → raw binary)"
    )
