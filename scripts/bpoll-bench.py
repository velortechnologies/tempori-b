"""Measure guest monotonic intervals, never host time or serial throughput."""
import os
from importlib import import_module

from board import BOARD, run_bird

os.environ["TEMPORI_BPOLL"] = "1"
capture = import_module("smp-pair").capture
out = capture(run_bird("smp=3 user=dynamic"), b"bpoll: cross-cpu, IPC, HUP OK")
print(f"QEMU {BOARD.name}, 3 CPUs, 256 samples per case: p50 p99 max")
for line in out.splitlines():
    if line.startswith("bpoll"):
        print(line)
