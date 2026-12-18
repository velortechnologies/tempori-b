"""Lifecycle, forced exit, fault cleanup and generation-safe signal delegation."""
from importlib import import_module

capture = import_module("smp-pair").capture
for n in range(5):
    for cpu in (3, 8):
        out = capture(["./run-bird", f"smp={cpu}", "user=proc"], b"] 0: ready")
        if "proc: lifecycle OK" not in out or "procd: 128 reaped" not in out:
            raise SystemExit(out[-1600:])
        print(f"{n+1}/5 SMP={cpu}: 128 reaped", flush=True)
