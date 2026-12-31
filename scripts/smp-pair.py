"""Bounded QEMU boots: actual initrd ELF, mailbox integrity and isolation."""
import os
from pathlib import Path
import select
import signal
import subprocess
import time

from board import BOARD, run_bird

ROOT = Path(__file__).resolve().parents[1]


def boot(n, fault):
    args = run_bird(f"smp={n} user={'pi-fault' if fault else 'pi'}")
    if n >= 4:
        args += ["isolated=2", "dedicated=3"]
    text = capture(args, b"] 0: ready")
    checks = [
        "] 0: ready" in text, text.count(" online") == n,
        text.count("pi rounds=256 SGI=") == n-1,
        text.count("EL0 CPU1 d <-> CPU2 k: pi rounds=1000") == 1,
        text.count("CPU2 RX fault contained") == int(fault),
    ]
    if n >= 4:
        checks += [f"CPU0 <-> CPU{i} pi rounds=256 SGI=0\n" in text for i in (2, 3)]
        checks.append("dedicated quiet=20ms ticks=0 deadline_irqs=1" in text)
    if not all(checks):
        raise SystemExit(f"{args}: {text[-1600:]}")


def capture(args, marker):
    p = subprocess.Popen(args, cwd=ROOT, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                         stderr=subprocess.STDOUT, start_new_session=True)
    data = b""
    try:
        until = time.monotonic() + 15
        while time.monotonic() < until:
            if not select.select([p.stdout], [], [], max(0, until-time.monotonic()))[0]:
                break
            chunk = os.read(p.stdout.fileno(), 8192)
            if not chunk:
                break
            data += chunk
            if marker in data:
                break
    finally:
        if p.poll() is None:
            try:
                p.communicate(b"\x01x", timeout=2)
            except subprocess.TimeoutExpired:
                os.killpg(p.pid, signal.SIGTERM)
                p.wait(timeout=3)
    text = data.decode(errors="replace").replace("\r", "")
    if marker.decode() not in text:
        raise SystemExit(f"{args}: {text[-1200:]}")
    return text


if __name__ == "__main__":
    for opts, expected in [
        ("smp=2 user=preempt", "spinner preempted, witness exited"),
        ("smp=2 user=local", "same CPU verified rounds=1000"),
        ("smp=3 user=gone", "peer exit verified"),
        ("smp=3 user=quad", "quad verified rounds=2000"),
        (f"{BOARD.reserved} user=quad", "quad verified rounds=2000"),
        ("smp=4 job=3:/sbin/init", "Hello from userspace! Pi!"),
        ("smp=3 dedicated=1 user=local", "invalid job placement"),
    ]:
        capture(run_bird(opts), expected.encode())
        print(f"{opts}: OK", flush=True)
    for i in range(20):
        boot((3, 4, BOARD.cores, BOARD.cores)[i % 4], (i // 4 + i) % 2 == 1)
        print(f"EL0 pair {i+1}/20 OK", flush=True)
