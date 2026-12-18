"""MM acceptance: private heaps, preemption, and reclamation after faults."""
import sys
from importlib import import_module

capture = import_module("smp-pair").capture
for n in range(int(sys.argv[1]) if len(sys.argv)>1 else 1):
    for args, marker in [
        ("smp=3 user=heap", "mm: four jobs reclaimed"),
        ("smp=8 isolated=2 dedicated=3 user=heap", "mm: four jobs reclaimed"),
        ("smp=4 isolated=1 dedicated=2 user=heap-fault", "mm: RX fault reclaimed"),
    ]:
        out = capture(["./run-bird", *args.split()], b"] 0: ready")
        if marker not in out:
            raise SystemExit(out[-1200:])
        print(n, args, marker, flush=True)
