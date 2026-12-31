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
    next_out_toggle,
    toggle_problem,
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


def transfer(
    pid: int, packets: int, *, left: int = 0, ep: int = 1, way: int = 1, bulk: bool = True
) -> str:
    """Trace of one channel transfer. ``left`` is the packet count that the core did not use.

    ``way`` is 1 for IN and 0 for OUT.
    """
    char = 0x80000000 | way << 15 | ep << 11 | (2 if bulk else 0) << 18 | 512
    size = packets << 19 | (2 if pid else 0) << 29
    line = "usb_dwc2_hreg1_write  0x0{at:03x} {name:<8}1 val 0x{val:08x} old 0x{old:08x} result 0x0\n"
    return (
        line.format(at=0x530, name="HCTSIZ", val=size, old=0)
        + line.format(at=0x520, name="HCCHAR", val=char, old=0)
        # The next transfer on the channel shows what the core left in HCTSIZ.
        + line.format(at=0x530, name="HCTSIZ", val=0, old=left << 19)
    )


class ToggleTest(unittest.TestCase):
    def test_toggle_advances_once_per_packet(self):
        trace = transfer(0, 1) + transfer(1, 6) + transfer(1, 1) + transfer(0, 2)

        self.assertIsNone(toggle_problem(trace))

    def test_toggle_once_per_transfer_is_found(self):
        trace = transfer(0, 6) + transfer(1, 1)

        self.assertIn("sent DATA1, expected DATA0", toggle_problem(trace))

    def test_short_transfer_counts_the_packets_that_moved(self):
        trace = transfer(0, 2) + transfer(0, 6, left=5) + transfer(1, 1)

        self.assertIsNone(toggle_problem(trace))

    def test_endpoints_have_their_own_toggle(self):
        trace = transfer(0, 2, ep=1) + transfer(0, 1, ep=2) + transfer(0, 1, ep=1)

        self.assertIsNone(toggle_problem(trace))

    def test_control_transfers_are_ignored(self):
        self.assertIsNone(toggle_problem(transfer(1, 1, bulk=False) + transfer(0, 2)))

    def test_port_reset_restarts_the_toggles(self):
        reset = "usb_dwc2_hreg0_write  0x0440 HPRT0     val 0x00001101 old 0x00001001 result 0x00001101\n"
        change = "usb_dwc2_hreg0_write  0x0440 HPRT0     val 0x0000100b old 0x0000100f result 0x00001005\n"
        start = transfer(0, 2) + transfer(0, 1)

        self.assertIsNone(toggle_problem(start + reset + transfer(0, 1)))
        self.assertIn("sent DATA0, expected DATA1", toggle_problem(start + change + transfer(0, 1)))

    def test_next_out_toggle_follows_the_finished_transfers(self):
        out, status = transfer(0, 1, ep=2, way=0), transfer(0, 1, ep=1)

        self.assertEqual(next_out_toggle(out + status), 1)
        self.assertEqual(next_out_toggle(out + status + transfer(1, 1, ep=2, way=0) + status), 0)

    def test_next_out_toggle_is_unknown_during_an_out_transfer(self):
        running = transfer(0, 1, ep=2, way=0).splitlines(keepends=True)[:-1]

        self.assertIsNone(next_out_toggle("".join(running)))

    def test_trace_without_an_even_transfer_proves_nothing(self):
        self.assertIn("no bulk transfer", toggle_problem(transfer(0, 1) + transfer(1, 1)))


if __name__ == "__main__":
    unittest.main()
