"""Measure guest monotonic intervals, never host time or serial throughput."""
import os
from importlib import import_module

os.environ["TEMPORI_BPOLL"] = "1"
capture = import_module("smp-pair").capture
out = capture(["./run-bird", "smp=3", "user=dynamic"], b"bpoll: cross-cpu, IPC, HUP OK")
print("QEMU virt, 3 CPUs, 256 samples per case: p50 p99 max")
for line in out.splitlines():
    if line.startswith("bpoll"):
        print(line)
