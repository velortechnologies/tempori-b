"""Bare PE admission, DAIF/IRQ isolation, EL0 SVC and fault containment."""
from importlib import import_module

capture = import_module("smp-pair").capture
for args, expected in [
    ("smp=2 bare=1", {1: "parked"}),
    ("smp=2 bare=1 barejob=1:/sbin/barecheck barewait", {1: "exit=0"}),
    ("smp=4 bare=2-3 barejob=2:/sbin/barefault barejob=3:/sbin/barecheck barewait",
     {2: "fault contained", 3: "exit=0"}),
    ("smp=8 isolated=2 dedicated=3 bare=6-7 barejob=7:/sbin/barecheck barewait user=dynamic",
     {6: "parked", 7: "exit=0"}),
]:
    out = capture(["./run-bird", *args.split()], b"] 0: ready")
    for cpu, result in expected.items():
        if result == "exit=0":
            result += " timer=off timer_irqs=0 SGI=0"
        if (f"CPU{cpu} bare online" not in out or
                f"bare CPU{cpu} {result}" not in out or
                f"CPU0 <-> CPU{cpu} " in out or f"CPU{cpu} timer_irqs=" in out):
            raise SystemExit(out[-2200:])
    if "dynamic" in args and not all(s in out for s in (
            "dedicated quiet=20ms", "inspect: system", "inspect: bare placement rejected", "proc: lifecycle OK")):
        raise SystemExit(out[-2000:])
    print(args, "OK", flush=True)
