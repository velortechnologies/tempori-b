"""Static jobs ABI integration. Run from repository root on development host."""
import re
import sys
from importlib import import_module

from board import BOARD, run_bird

capture = import_module("smp-pair").capture
runs = int(sys.argv[1]) if len(sys.argv)>1 else 1
for n in range(runs):
    for mode, flags, marker in [
        ("contract","smp=3","contract"),
        ("contract","smp=4 isolated=1 dedicated=2","contract"),
        ("cycle","smp=3","cycle"),
        ("load","smp=3","load"),
        ("donate","smp=3","donation"),
        ("donate",BOARD.reserved,"donation"),
    ]:
        out = capture(run_bird(f"{flags} user={mode}"), f"smp: {marker} OK".encode())
        if mode=="load":
            lo,avg,hi=map(int,re.search(r"RTT ns min/mean/max (\d+) (\d+) (\d+)",out).groups())
            if not 0<lo<=avg<=hi:raise SystemExit("invalid RTT")
            print(f"{n} {flags} {mode}: OK 512 RTT ns {lo} {avg} {hi}",flush=True)
            continue
        if mode=="contract":
            late=int(re.search(r"overshoot ns max=(\d+)",out)[1])
            print(f"{n} {flags} {mode}: OK 32 deadlines max late {late} ns",flush=True)
        else:
            print(f"{n} {flags} {mode}: OK",flush=True)
