"""Read the native proc view from EL0 and recycle an IPC issuer."""
from importlib import import_module

from board import BOARD, run_bird

capture = import_module("smp-pair").capture
for cpu in (3, BOARD.cores):
    out = capture(run_bird(f"smp={cpu} user=bird"), b"] 0: ready")
    for marker in ("Pid: 0\nCPU: 1\nState: running", "Pid: 5\nCPU: 2\nState:",
                   "bird: 32 generations OK", "proc: lifecycle OK"):
        if marker not in out:
            raise SystemExit(out[-1600:])
    print(f"SMP={cpu}: bird + 32 issuer generations OK", flush=True)
