"""Bare PE admission, DAIF/IRQ isolation, EL0 SVC and fault containment."""
from importlib import import_module

from board import BOARD, run_bird

capture = import_module("smp-pair").capture
# Dynamic tasks need two shared cores beside core 0, so four cores leave one bare core.
if BOARD.cores >= 8:
    MIXED = ("smp=8 isolated=2 dedicated=3 bare=6-7 barejob=7:/sbin/barecheck barewait user=dynamic",
             {6: "parked", 7: "exit=0"})
else:
    MIXED = ("smp=4 bare=3 barejob=3:/sbin/barecheck barewait user=dynamic", {3: "exit=0"})
for args, expected in [
    ("smp=2 bare=1", {1: "parked"}),
    ("smp=2 bare=1 barejob=1:/sbin/barecheck barewait", {1: "exit=0"}),
    ("smp=4 bare=2-3 barejob=2:/sbin/barefault barejob=3:/sbin/barecheck barewait",
     {2: "fault contained", 3: "exit=0"}),
    MIXED,
]:
    out = capture(run_bird(args), b"] 0: ready")
    for cpu, result in expected.items():
        if result == "exit=0":
            result += " timer=off timer_irqs=0 SGI=0"
        if (f"CPU{cpu} bare online" not in out or
                f"bare CPU{cpu} {result}" not in out or
                f"CPU0 <-> CPU{cpu} " in out or f"CPU{cpu} timer_irqs=" in out):
            raise SystemExit(out[-2200:])
    markers = ["inspect: system", "inspect: bare placement rejected", "proc: lifecycle OK"]
    if "dedicated" in args:
        markers.append("dedicated quiet=20ms")
    if "dynamic" in args and not all(s in out for s in markers):
        raise SystemExit(out[-2000:])
    print(args, "OK", flush=True)
