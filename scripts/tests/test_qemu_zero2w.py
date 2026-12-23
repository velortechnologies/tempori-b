"""Unit tests for scripts/qemu_zero2w.py (no QEMU needed; `dtc` builds the DTB)."""

import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from qemu_zero2w import (  # noqa: E402
    FORBIDDEN,
    build_dtb,
    cpu_count,
    dma_break_verdict,
    find_forbidden,
    i2c_bus_control_args,
    i2c_device_args,
    i2c_eeprom,
    next_out_toggle,
    profile_problem,
    run_machine,
    set_i2c_pull_ups,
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

    def test_reserved_memory_leaves_the_top_pages(self):
        with tempfile.TemporaryDirectory() as tmp:
            dts = decompile(build_dtb(Path(tmp) / "z.dtb", free_pages=48))

        # The GPU of raspi3ap keeps the top 64 MiB of the 512 MiB.
        self.assertIn(f"reg = <0x00 {hex((448 << 20) - 48 * 4096)}>", dts)
        self.assertIn("reserved-memory", dts)

    def test_top_pages_can_be_reserved(self):
        with tempfile.TemporaryDirectory() as tmp:
            text = decompile(build_dtb(Path(tmp) / "z.dtb", reserved_top=2))
        self.assertIn("reg = <0x1bffe000 0x2000>", re.sub(r"\s+", " ", text))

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


class I2cTest(unittest.TestCase):
    def test_device_registers_hold_their_number_but_the_id(self):
        data = i2c_eeprom()

        self.assertEqual(len(data), 512)
        self.assertEqual([data[i] for i in (0, 0x0E, 0x0F, 0x10, 0xFF)], [0, 0x0E, 0x6B, 0x10, 0xFF])

    def test_upper_half_mirrors_the_registers(self):
        data = i2c_eeprom()

        self.assertEqual(data[256:], data[:256])

    def test_device_sits_on_the_header_bus(self):
        args = " ".join(i2c_device_args(Path("/x/rom.bin")))

        self.assertIn("bus=i2c-bus.1,address=0x6a", args)
        self.assertIn("file=/x/rom.bin", args)

    def test_pull_ups_are_set_while_the_cores_are_stopped(self):
        args = i2c_bus_control_args(Path("/x"))

        self.assertIn("-S", args)
        self.assertIn("unix:/x/qtest.sock,server=on,wait=off", args)

    def test_pull_ups_raise_both_bus_lines(self):
        ours, qemu = socket.socketpair()
        with ours, qemu:
            qemu.sendall(b"OK\n")
            set_i2c_pull_ups(ours)
            self.assertEqual(qemu.recv(64), b"writel 0x3f20001c 0xc\n")

    def test_refused_pull_ups_stop_the_run(self):
        ours, qemu = socket.socketpair()
        with ours, qemu:
            qemu.sendall(b"FAIL Unknown command\n")
            with self.assertRaises(SystemExit):
                set_i2c_pull_ups(ours)

    def test_a_failed_release_stops_the_paused_machine(self):
        start = time.monotonic()
        with mock.patch("qemu_zero2w.release_with_pull_ups", side_effect=SystemExit("refused")):
            with self.assertRaisesRegex(SystemExit, "refused"):
                run_machine(["sleep", "10"], Path.cwd(), stopped=Path("/x"))
        self.assertLess(time.monotonic() - start, 5)


class ProfileTest(unittest.TestCase):
    def test_counts_the_requested_cores(self):
        self.assertEqual(cpu_count([]), 1)
        self.assertEqual(cpu_count(["user=bsh", "smp=4"]), 4)

    def test_accepts_the_profiles_without_virtual_devices(self):
        for line in ("smp=4 user=bsh", "smp=1 user=bsh", "smp=4 isolated=2 user=dynamic", "smp=2 user=usb", "user=bsh", ""):
            self.assertIsNone(profile_problem(line.split()), line)

    def test_rejects_more_cores_than_the_board_has(self):
        for word in ("smp=5", "smp=0", "smp=probe", "smp="):
            self.assertIn("smp=1..4", profile_problem([word]), word)

    def test_rejects_profiles_that_need_devices_of_virt(self):
        for word in ("user=net", "user=nettest", "user=unified", "user=drivers", "drivers=virt"):
            self.assertIn(word, profile_problem(["smp=4", word]), word)

    def test_rejects_a_profile_with_too_few_cores(self):
        for line, cores in (
            ("user=usb", 2),
            ("smp=1 dynroot=/sbin/i2ccheck", 2),
            ("job=1:/sbin/init", 2),
            ("smp=2 user=dynamic", 3),
        ):
            self.assertIn(f"smp={cores}..4", profile_problem(line.split()) or "", line)


if __name__ == "__main__":
    unittest.main()
