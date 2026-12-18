"""Unit tests for scripts/qemu_common.py helpers (no QEMU needed)."""

import os
import subprocess
import sys
import time
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from qemu_common import (  # noqa: E402
    cargo_target_dir,
    irq_wakes,
    kernel_elf,
    repo_root,
    stream_until,
)


class StreamUntilTest(unittest.TestCase):
    def test_partial_line_does_not_block_past_deadline(self):
        child = subprocess.Popen(
            [sys.executable, "-c", "import sys,time; sys.stdout.write('abc'); sys.stdout.flush(); time.sleep(30)"],
            stdout=subprocess.PIPE,
            stdin=subprocess.DEVNULL,
        )
        try:
            start = time.monotonic()
            found, data = stream_until(child, [b"never"], 1.0, echo=False)
            elapsed = time.monotonic() - start
        finally:
            child.kill()
            child.wait()

        self.assertLess(elapsed, 3.0)
        self.assertEqual(found, {b"never": False})
        self.assertEqual(data, b"abc")

    def test_needle_split_across_reads_is_found(self):
        child = subprocess.Popen(
            [sys.executable, "-c", "import sys,time; sys.stdout.write('usbd: bot '); sys.stdout.flush(); time.sleep(0.2); print('sector0 OK')"],
            stdout=subprocess.PIPE,
            stdin=subprocess.DEVNULL,
        )
        try:
            found, _ = stream_until(child, [b"usbd: bot sector0 OK"], 5.0, echo=False)
        finally:
            child.kill()
            child.wait()

        self.assertEqual(found, {b"usbd: bot sector0 OK": True})


class CargoTargetDirTest(unittest.TestCase):
    def test_honors_cargo_target_dir(self):
        old = os.environ.get("CARGO_TARGET_DIR")
        os.environ["CARGO_TARGET_DIR"] = "/tmp/tempori-target-probe"
        try:
            path = cargo_target_dir(repo_root())
            elf = kernel_elf(repo_root())
        finally:
            if old is None:
                os.environ.pop("CARGO_TARGET_DIR")
            else:
                os.environ["CARGO_TARGET_DIR"] = old

        self.assertEqual(path, Path("/tmp/tempori-target-probe"))
        self.assertEqual(
            elf,
            Path("/tmp/tempori-target-probe/aarch64-unknown-none-softfloat/debug/kernel"),
        )


if __name__ == "__main__":
    unittest.main()


class MachineTest(unittest.TestCase):
    def test_usb_machine_has_no_ecam_override(self):
        scripts = Path(__file__).resolve().parents[1]
        hits = [
            f.name
            for f in scripts.glob("*.py")
            if "highmem-ecam" in f.read_text()
        ]

        self.assertEqual(hits, [])
        self.assertFalse(hasattr(__import__("qemu_common"), "qemu_machine_usb_xhci"))


class IrqWakesTest(unittest.TestCase):
    def test_reads_count(self):
        self.assertEqual(irq_wakes(b"x\nusbd: irq wakes=12\nusbd: ready\n"), 12)

    def test_zero_wakes_is_zero(self):
        self.assertEqual(irq_wakes(b"usbd: irq wakes=0\n"), 0)

    def test_missing_line_is_zero(self):
        self.assertEqual(irq_wakes(b"usbd: bot sector0 OK\n"), 0)

    def test_truncated_number_is_not_counted(self):
        self.assertEqual(irq_wakes(b"usbd: irq wakes="), 0)
