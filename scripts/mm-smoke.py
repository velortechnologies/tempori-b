"""MM acceptance: private heaps, preemption, and reclamation after faults."""
import sys
from importlib import import_module

from board import BOARD, run_bird

capture = import_module("smp-pair").capture
for n in range(int(sys.argv[1]) if len(sys.argv)>1 else 1):
    for args, marker in [
        ("smp=3 user=heap", "mm: four jobs reclaimed"),
        (f"{BOARD.reserved} user=heap", "mm: four jobs reclaimed"),
        ("smp=4 isolated=1 dedicated=2 user=heap-fault", "mm: RX fault reclaimed"),
    ]:
        out = capture(run_bird(args), b"] 0: ready")
        if marker not in out:
            raise SystemExit(out[-1200:])
        print(n, args, marker, flush=True)
