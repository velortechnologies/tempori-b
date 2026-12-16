"""Bounded QEMU boots: actual initrd ELF, mailbox integrity and isolation."""
import os
from pathlib import Path
import select
import signal
import subprocess
import time

ROOT = Path(__file__).resolve().parents[1]


def boot(n, fault):
    args = ["./run", f"smp={n}", "user=pi-fault" if fault else "user=pi"]
    if n >= 4:
        args += ["isolated=2", "dedicated=3"]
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
            if b"] 0: ready" in data:
                break
    finally:
        if p.poll() is None:
            try:
                p.communicate(b"\x01x", timeout=2)
            except subprocess.TimeoutExpired:
                os.killpg(p.pid, signal.SIGTERM)
                p.wait(timeout=3)
    text = data.decode(errors="replace").replace("\r", "")
    checks = [
        "] 0: ready" in text, text.count(" online") == n,
        text.count("пі rounds=256 SGI=") == n-1,
        text.count("EL0 CPU1 Dorian <-> CPU2 Kira: пі rounds=1000") == 1,
        text.count("CPU2 RX fault contained") == int(fault),
    ]
    if n >= 4:
        checks += [f"CPU0 <-> CPU{i} пі rounds=256 SGI=0\n" in text for i in (2, 3)]
        checks.append("dedicated quiet=20ms ticks=0 deadline_irqs=1" in text)
    if not all(checks):
        raise SystemExit(f"{args}: {text[-1600:]}")


if __name__ == "__main__":
    for i in range(20):
        boot((3, 4, 8, 8)[i % 4], (i // 4 + i) % 2 == 1)
        print(f"EL0 pair {i+1}/20 OK", flush=True)
