"""Real scheduled RAMFS policy service and two clients."""
from importlib import import_module

from board import BOARD, run_bird

capture = import_module("smp-pair").capture
for n in range(5):
    for flags in ("smp=3", BOARD.reserved):
        out = capture(run_bird(f"{flags} user=caps"), b"] 0: ready")
        if ("caps: EL0 policy and revocation OK" not in out
                or "ramfs: /sbin: init capd procd captest" not in out):
            raise SystemExit(out[-1600:])
        print(f"{n+1}/5 {flags} caps OK", flush=True)
