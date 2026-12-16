"""Boot the trusted EL0 init probe, then repeat with a deliberate RX write."""
import importlib
import re
import subprocess
import tempfile
from pathlib import Path

s = importlib.import_module("qemu-smoke")
q = s.find_qemu()
if not q:
    raise SystemExit("QEMU required")

for fault in (False, True):
    with tempfile.TemporaryDirectory() as d:
        path = Path(d)
        exe = path / "init"
        archive = path / "ramfs.tar"
        dt = path / "merged.dtb"
        subprocess.run([
            "rustc", "--edition", "2024", "--target", "aarch64-unknown-none-softfloat",
            "-C", "panic=abort", "-C", "opt-level=s",
            "-C", "link-arg=-Tuserspace/init/init.ld", "-C", "link-arg=-zmax-page-size=4096",
            *(["--cfg", "fault_probe"] if fault else []),
            "userspace/init/main.rs", "-o", str(exe),
        ], check=True)
        s.write_initrd_tar(str(archive), exe.read_bytes())
        m = s.qemu_machine()
        s.merge_virt_dtb_initrd_chosen(q, m, path / "base.dtb", dt, archive,
                                       load_addr=s.INITRD_PHYS_LOAD)
        text = s.run_capture(q, s.kernel_elf(release=True), m, 4, "user=init",
                             merged_dtb=dt, initrd_loader=archive,
                             initrd_load_addr=s.INITRD_PHYS_LOAD)
        print(text[-350:], flush=True)
        err = s.check_regular(text)
        if err:
            raise SystemExit(err)
        markers = ["Hello from userspace! Pi!", "el0: fault contained" if fault
                   else "el0: init exit 0", "] 0: ready"]
        cursor = 0
        for marker in markers:
            cursor = text.index(marker, cursor) + len(marker)
        if fault:
            esr = int(re.search(r"el0: exception ESR=(\d+)", text).group(1))
            if esr >> 26 != 0x24 or not esr & 64 or esr & 63 != 15:
                raise SystemExit(f"unexpected fault: {esr:#x}")
