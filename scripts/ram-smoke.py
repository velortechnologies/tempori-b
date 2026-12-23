"""MM-7..12: exact upper bounds and physical accounting."""
from importlib import import_module
import os
import re

from board import BOARD, run_bird

capture = import_module("smp-pair").capture
overhead = None
for mib, reserved in BOARD.ram_cases:
    os.environ["TEMPORI_RAM_MIB"] = str(mib)
    os.environ["TEMPORI_TEST_RESERVE_TOP"] = str(int(bool(reserved)))
    out = capture(run_bird("smp=3 user=heap mm=probe"), b"] 0: ready")
    size, free = map(int, re.search(r"mm: MiB=(\d+) free_pages=(\d+)", out).groups())
    high = int(re.search(r"mm: high page=(\d+)", out)[1])
    cost = mib * 256 - free - reserved
    if overhead is None:
        overhead = cost
    if (size != mib or high != (BOARD.ram_base_mib+mib)*256-1-reserved or cost != overhead
            or free <= 0 or "mm: four jobs reclaimed" not in out):
        raise SystemExit(out[-2000:])
    print(f"{mib} MiB reserved={reserved}: free={free} top={hex(high*4096)} OK",flush=True)
