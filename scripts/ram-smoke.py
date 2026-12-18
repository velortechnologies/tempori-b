"""MM-7..12 virt: exact upper bounds and physical accounting."""
from importlib import import_module
import os
import re

capture = import_module("smp-pair").capture
overhead = None
for mib, reserved in [(48,0),(64,0),(129,0),(129,2),(512,0),(1025,0),(2048,0),(3072,0)]:
    os.environ["TEMPORI_RAM_MIB"] = str(mib)
    os.environ["TEMPORI_TEST_RESERVE_TOP"] = str(int(bool(reserved)))
    out = capture("./run-bird smp=3 user=heap mm=probe".split(), b"] 0: ready")
    size, free = map(int, re.search(r"mm: MiB=(\d+) free_pages=(\d+)", out).groups())
    high = int(re.search(r"mm: high page=(\d+)", out)[1])
    cost = mib * 256 - free - reserved
    if overhead is None:
        overhead = cost
    if (size != mib or high != (1024+mib)*256-1-reserved or cost != overhead
            or free <= 0 or "mm: four jobs reclaimed" not in out):
        raise SystemExit(out[-2000:])
    print(f"{mib} MiB reserved={reserved}: free={free} top={hex(high*4096)} OK",flush=True)
