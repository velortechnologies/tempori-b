"""Run after a release build for QEMU virt (just test-smp)."""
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
