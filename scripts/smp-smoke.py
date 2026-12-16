"""Run after a release build for QEMU virt (just test-smp)."""
import re
import subprocess
from importlib import import_module

from qemu_common import find_qemu, kernel_elf

smoke = import_module("qemu-smoke")
qemu = find_qemu()
if not qemu:
    raise SystemExit("QEMU required")

for cpus, expected in (
    (2, ["smp: CPU1 online EL1", "smp: verified round trips=10000"]),
    (1, ["smp: CPU_ON failed"]),
):
    text = smoke.run_capture(
        qemu, kernel_elf(release=True), "virt,gic-version=3", 8,
        "smp=probe mode=test-scheduler", cpus=cpus,
    )
    markers = [line for line in text.splitlines() if line.startswith("smp:")]
    err = smoke.check_test_scheduler(text)
    if markers != expected or err is not None:
        raise SystemExit(f"smp={cpus}: {markers!r} {err}\n{text[-1000:]}")
    print(f"smp={cpus}: {markers}, scheduler OK", flush=True)

# Build each variant in sequence: Cargo writes both to the same ELF.

build = ["cargo", "build", "--locked", "--release", "-p", "kernel",
         "--target", "aarch64-unknown-none-softfloat"]
subprocess.run(build + ["--features", "smp"], check=True)
for cpus, policy, roles in [
    (1, "", ["shared"]),
    (2, "", ["shared"] * 2),
    (4, "isolated=2 dedicated=3", ["shared", "shared", "isolated", "dedicated"]),
    (8, "isolated=2-4,6 dedicated=5,7",
     ["shared", "shared", "isolated", "isolated", "isolated", "dedicated", "isolated", "dedicated"]),
]:
    text = smoke.run_capture(qemu, kernel_elf(release=True), "virt,gic-version=3", 4,
                             f"smp={cpus} {policy} mode=test-scheduler", cpus=cpus)
    err = smoke.check_test_scheduler(text)
    if err:
        raise SystemExit(f"{err}: {text[-1200:]}")
    for cpu, role in enumerate(roles):
        if f"smp: CPU{cpu} {role} online" not in text:
            raise SystemExit(text[-1200:])
        if cpu:
            match = re.search(rf"smp: CPU{cpu} timer_irqs=(\d+) wakes=(\d+) affinity OK", text)
            if not match or not (
                (int(match[1]) == 1 and int(match[2]) == 0) if role == "dedicated" else (int(match[1]) >= 5 and int(match[2]) >= 3)
            ):
                raise SystemExit(text[-1200:])
            transfer = re.search(rf"smp: CPU0 <-> CPU{cpu} pi rounds=256 SGI=(\d+)", text)
            if not transfer or ((int(transfer[1]) > 1) if role == "shared" else (int(transfer[1]) == 0)) is False:
                raise SystemExit(text[-1200:])
    if text.count("dedicated quiet=20ms ticks=0 deadline_irqs=1") != roles.count("dedicated"):
        raise SystemExit(text[-1200:])
    print(f"{cpus} CPUs: roles, timer preemption and scheduler OK", flush=True)

for args, marker in [
    ("smp=2 isolated=1 dedicated=1", "invalid topology"),
    ("smp=2 dedicated=0", "invalid topology"),
    ("smp=3", "CPU_ON failed or timed out"),
]:
    text = smoke.run_capture(qemu, kernel_elf(release=True), "virt,gic-version=3", 3, args, cpus=2)
    if marker not in text or "] 0: ready" in text:
        raise SystemExit(f"{args}: {text[-1200:]}")
    print(f"{args}: rejected as expected", flush=True)

for mode, check in [
    ("test-ipc", smoke.check_test_ipc),
    ("test-hard-realtime-smoke", smoke.check_test_hard_realtime_smoke),
    ("test-hard-realtime-ipc", smoke.check_test_hard_realtime_ipc),
]:
    if mode == "test-hard-realtime-smoke":
        subprocess.run(build + ["--features", "smp,rt-bench"], check=True)
    text = smoke.run_capture(qemu, kernel_elf(release=True), "virt,gic-version=3", 8,
                             f"smp=4 isolated=2 dedicated=3 mode={mode}", cpus=4)
    if check(text) or text.count("affinity OK") != 3:
        raise SystemExit(f"{mode}: {check(text)} {text[-1200:]}")
    print(f"SMP: {mode} OK", flush=True)
subprocess.run(build, check=True)
