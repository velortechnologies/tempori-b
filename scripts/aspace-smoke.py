"""EL0 hardware faults, generation recycling, real page accounting."""
from importlib import import_module
import os
import re
import sys

from board import BOARD, run_bird

capture = import_module("smp-pair").capture
base = 1 << 32
top = base + (2 << 20)
for n in range(int(sys.argv[1]) if len(sys.argv)>1 else 1):
    for cpu in (3, BOARD.cores):
        out = capture(run_bird(f"smp={cpu} user=aspace"), b"] 0: ready")
        faults = [tuple(map(int, x)) for x in re.findall(
            r"AS fault EC=(\d+) ISS=(\d+) FAR=(\d+)", out)]
        if (len(faults)!=6 or faults[0]!=(36,71,top-8*4096-8)
            or faults[1]!=(36,79,base) or faults[2][:2]!=(36,79)
            or faults[3][:2]!=(32,15) or faults[4]!=(36,71,top-4*4096-8)
            or faults[5]!=(32,15,faults[2][2])
            or not base+4096 < faults[2][2] < faults[3][2] < top
            or "AAAAAAAAAS: private images + fault recovery OK" not in out
            or "proc: lifecycle OK" not in out):
            raise SystemExit(out[-1600:])
        print(f"{n+1} SMP={cpu}: 16 peers, 6 verified faults, recovery + reclaim OK", flush=True)

os.environ["TEMPORI_AS_OOM"] = "1"
out = capture(run_bird("smp=3 user=aspace"), b"] 0: ready")
if not all(s in out for s in ("free_pages=48\n", "AS: OOM rollback + recovery OK", "proc: lifecycle OK")):
    raise SystemExit(out[-1600:])
print("48 free frames: partial load rollback + fresh child OK")
