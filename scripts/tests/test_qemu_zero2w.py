"""Unit tests for scripts/qemu_zero2w.py (no QEMU needed; `dtc` builds the DTB)."""

import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from qemu_zero2w import (  # noqa: E402
    FORBIDDEN,
    build_dtb,
    dma_break_verdict,
    find_forbidden,
    zero2w_qemu_argv,
)


def decompile(dtb: Path) -> str:
    return subprocess.run(
        ["dtc", "-I", "dtb", "-O", "dts", str(dtb)],
        check=True,
        capture_output=True,
        text=True,
    ).stdout


@unittest.skipUnless(shutil.which("dtc"), "dtc missing")
class DtbTest(unittest.TestCase):
    def test_dma_ranges_present_by_default(self):
        with tempfile.TemporaryDirectory() as tmp:
            dts = decompile(build_dtb(Path(tmp) / "z.dtb"))

        self.assertIn("dma-ranges = <0xc0000000 0x00 0x3f000000>", dts)

    def test_dma_ranges_can_be_removed(self):
        with tempfile.TemporaryDirectory() as tmp:
            dts = decompile(build_dtb(Path(tmp) / "z.dtb", dma_ranges=False))

        self.assertNotIn("dma-ranges", dts)
        self.assertIn("usb@7e980000", dts)

    def test_env_switch_drops_dma_ranges(self):
        with mock.patch.dict(os.environ, {"ZERO_DTS_NO_DMA_RANGES": "1"}):
            with tempfile.TemporaryDirectory() as tmp:
                dts = decompile(build_dtb(Path(tmp) / "z.dtb"))

        self.assertNotIn("dma-ranges", dts)


class DmaBreakTest(unittest.TestCase):
    def test_expected_failure_is_accepted(self):
        self.assertIsNone(dma_break_verdict(1, "usb: no dma-ranges\nFAILED"))

    def test_unexpected_pass_is_rejected(self):
        self.assertIn("passed", dma_break_verdict(0, "usb: no dma-ranges"))

    def test_failure_without_marker_is_rejected(self):
        self.assertIn("usb: no dma-ranges", dma_break_verdict(1, "timeout"))


class ArgvTest(unittest.TestCase):
    def test_boot_contract_uses_dtb_initrd_and_append(self):
        argv = zero2w_qemu_argv(
            Path("k.img"), Path("z.dtb"), Path("i.tar"), "smp=2 user=usb",
            qemu="qemu-system-aarch64",
        )

        self.assertEqual(argv[argv.index("-M") + 1], "raspi3ap")
        self.assertEqual(argv[argv.index("-dtb") + 1], "z.dtb")
        self.assertEqual(argv[argv.index("-initrd") + 1], "i.tar")
        self.assertEqual(argv[argv.index("-append") + 1], "smp=2 user=usb")
        self.assertNotIn("loader", " ".join(argv))

    def test_extra_args_are_appended(self):
        argv = zero2w_qemu_argv(
            Path("k.img"), Path("z.dtb"), Path("i.tar"), "", extra=["-device", "x"],
            qemu="q",
        )

        self.assertEqual(argv[-2:], ["-device", "x"])


class ForbiddenTest(unittest.TestCase):
    def test_flags_fixed_initrd_traces(self):
        self.assertEqual(find_forbidden(b"ok\nusermode-1: fixed initrd at X\n"), [b"fixed initrd"])
        self.assertEqual(find_forbidden(b"ZERO_INITRD_LOAD"), [b"ZERO_INITRD"])
        self.assertEqual(find_forbidden(b"[usermode-1] /sbin/init: located"), [])

    def test_forbidden_list_is_not_empty(self):
        self.assertTrue(FORBIDDEN)


if __name__ == "__main__":
    unittest.main()
