"""Unit tests for scripts/board.py (no QEMU needed)."""

import os
import subprocess
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from board import BOARDS, by_name, run_bird  # noqa: E402

RUN_BIRD = Path(__file__).resolve().parents[2] / "run-bird"


class BoardTest(unittest.TestCase):
    def test_virt_is_the_default(self):
        for name in (None, "", "virt"):
            self.assertEqual(by_name(name).cores, 8)

    def test_zero2w_has_four_cores(self):
        self.assertEqual(by_name("zero2w").cores, 4)

    def test_boot_words_are_separate_arguments(self):
        self.assertEqual(run_bird("smp=3 user=bsh"), ["./run-bird", "smp=3", "user=bsh"])
        self.assertEqual(run_bird(""), ["./run-bird"])

    def test_every_board_reserves_the_same_cores(self):
        for board in BOARDS.values():
            self.assertEqual(board.reserved, f"smp={board.cores} isolated=2 dedicated=3")

    def test_each_board_has_its_usb_controller(self):
        virt, zero = by_name("virt"), by_name("zero2w")

        self.assertEqual((virt.usb_controller, virt.usb_env(storage=True)), ("xhci", {"USB_XHCI": "1"}))
        self.assertEqual((zero.usb_controller, zero.usb_env(storage=True)), ("dwc2", {"USB_ATTACH": "1"}))

    def test_a_board_without_storage_keeps_its_controller(self):
        self.assertEqual(
            by_name("virt").usb_env(storage=False), {"USB_XHCI": "1", "USB_NO_STORAGE": "1"}
        )
        self.assertEqual(by_name("zero2w").usb_env(storage=False), {"USB_ATTACH": "0"})

    def test_unknown_board_stops_the_test(self):
        with self.assertRaises(SystemExit):
            by_name("zero")


class RunBirdTest(unittest.TestCase):
    """`run-bird` refuses these before it builds anything."""

    def refusal(self, board: str, *words: str) -> str:
        done = subprocess.run(
            [str(RUN_BIRD), *words],
            env=dict(os.environ, TEMPORI_BOARD=board),
            capture_output=True,
            text=True,
            timeout=20,
        )
        self.assertNotEqual(done.returncode, 0)
        return done.stderr

    def test_takes_the_board_from_the_environment(self):
        self.assertIn("user=net needs the devices of QEMU virt", self.refusal("zero2w", "smp=4", "user=net"))

    def test_refuses_an_unknown_board(self):
        self.assertIn("TEMPORI_BOARD=zero", self.refusal("zero", "user=bsh"))


if __name__ == "__main__":
    unittest.main()
