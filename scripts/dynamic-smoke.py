"""One real EL0 supervisor, dynamically allocated children and real IRQs."""
from importlib import import_module
import sys
import re
capture = import_module("smp-pair").capture
for n in range(int(sys.argv[1]) if len(sys.argv)>1 else 1):
    for flags in ("smp=3", "smp=8 isolated=2 dedicated=3"):
        out = capture(["./run-bird", *flags.split(), "user=dynamic"], b"] 0: ready")
        shm_base=(1<<32)+(32<<21)
        faults=[(int(ec),int(iss),int(far)) for ec,iss,far in
                re.findall(r"dyn: fault EC=(\d+) ISS=(\d+) FAR=(\d+)",out)
                if int(far)>=shm_base]
        if faults!=[(36,79,shm_base),(36,6,shm_base),(36,6,shm_base),(32,15,shm_base)]:
            raise SystemExit(f"unexpected SHM faults: {faults}")
        for marker in (
            "stats: time conservation + idle + IRQ + 256 remote reads OK",
            "stats: PI events OK",
            "stats: blocked freeze + six runnable OK",
            "inspect: system + process + VM + access OK",
            "shm: 1024 shared rounds + remap OK",
            "shm: RO + revoke + unmap + NX + stale grant OK",
            "shm: owner kill + capacity OK",
            "threads: TLS registers OK",
            "threads: child CPU grant + reuse OK",
            "threads: join + futex OK",
            "threads: cancel + stale TID OK",
            "threads: shared heap + mutex OK",
            "threads: PI boost + restore OK",
            "threads: guard + detach OK",
            "threads: drain running + held",
            "16 live, stale PID + 60 reaps OK",
            "FIFO + EDF order OK",
            "RR preemption + SIMD/TLS OK",
            "inter-CPU PI + rollback OK",
            "blocking send + timeout OK",
            "FIFO tickless OK",
            "scoped kill + PID reuse OK",
            "channels + fault cleanup OK",
            "proc: lifecycle OK",
        ):
            if marker not in out:
                raise SystemExit(out[-1600:])
        if "isolated" in flags and "reserved CPUs rejected" not in out: raise SystemExit(out[-1600:])
        if "isolated" in flags and not all(f"CPU{i} pi rounds=256 SGI=0" in out for i in (2,3)):
            raise SystemExit(out[-1600:])
        print(n+1, flags, "OK",flush=True)

out = capture(["./run-bird", "smp=3", "dynroot=/sbin/dyninit"], b"dyn: scoped kill + PID reuse OK")
if "0: ready" not in out or "blocking send + timeout OK" not in out:
    raise SystemExit(out[-1600:])
print("ordinary dynroot boot OK", flush=True)
