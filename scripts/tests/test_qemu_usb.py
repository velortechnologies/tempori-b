"""Unit tests for scripts/qemu_usb.py device argument builders (no QEMU needed)."""

import json
import re
import socket
import sys
import tempfile
import threading
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from qemu_usb import (  # noqa: E402
    SCRATCH_BLOCKS,
    SCRATCH_LBA,
    Qmp,
    QmpError,
    ensure_smoke_image,
    image_problem,
    scratch_pattern,
    slots_in_use,
    virt_xhci_usb_device_args,
)

IMAGE = Path("/tmp/usb-test.img")


class VirtXhciArgsTest(unittest.TestCase):
    def test_direct_storage_on_root_port_1(self):
        args = virt_xhci_usb_device_args(IMAGE)

        self.assertIn("usb-storage,bus=xhci.0,port=1,drive=usbstick,id=usbmsd0", args)

    def test_hub_default_puts_storage_on_hub_port_1(self):
        args = virt_xhci_usb_device_args(IMAGE, hub=True)

        self.assertIn("usb-storage,bus=xhci.0,port=1.1,drive=usbstick,id=usbmsd0", args)

    def test_hub_port_selects_storage_port(self):
        args = virt_xhci_usb_device_args(IMAGE, hub=True, hub_port=3)

        self.assertIn("usb-storage,bus=xhci.0,port=1.3,drive=usbstick,id=usbmsd0", args)

    def test_hub_port_out_of_range_rejected(self):
        with self.assertRaises(ValueError):
            virt_xhci_usb_device_args(IMAGE, hub=True, hub_port=0)
        with self.assertRaises(ValueError):
            virt_xhci_usb_device_args(IMAGE, hub=True, hub_port=9)

    def test_no_storage_leaves_controller_only(self):
        args = virt_xhci_usb_device_args(IMAGE, storage=False)

        self.assertIn("qemu-xhci,id=xhci", args)
        self.assertFalse([a for a in args if "usb-storage" in a])


class ImageCheckTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.image = ensure_smoke_image(Path(tmp.name) / "disk.img")

    def poke(self, lba: int, data: bytes) -> None:
        with self.image.open("r+b") as f:
            f.seek(lba * 512)
            f.write(data)

    def test_untouched_image(self):
        self.assertIsNone(image_problem(self.image, written=False))
        self.assertIn(f"first LBA {SCRATCH_LBA}", image_problem(self.image, written=True))

    def test_written_image(self):
        self.poke(SCRATCH_LBA, scratch_pattern())

        self.assertIsNone(image_problem(self.image, written=True))
        self.assertIsNotNone(image_problem(self.image, written=False))

    def test_stray_write_is_found(self):
        self.poke(SCRATCH_LBA, scratch_pattern())
        self.poke(SCRATCH_LBA + SCRATCH_BLOCKS, b"x")

        self.assertIn("1 blocks", image_problem(self.image, written=True))

    def test_scratch_area_matches_blkread(self):
        root = Path(__file__).resolve().parents[2]
        source = (root / "userspace/blkread/main.rs").read_text()

        lba = re.search(r"const SCRATCH_LBA: u32 = (\d+);", source)
        extra = re.search(r"const SCRATCH_BLOCKS: usize = MAX_BLOCKS as usize \+ (\d+);", source)

        self.assertEqual(int(lba[1]), SCRATCH_LBA)
        self.assertEqual(8 + int(extra[1]), SCRATCH_BLOCKS)


class QmpTest(unittest.TestCase):
    """The client against a scripted server."""

    def serve(self, replies: list[list[dict]]) -> tuple[Path, list[dict]]:
        tmp = tempfile.TemporaryDirectory(dir="/tmp")
        self.addCleanup(tmp.cleanup)
        path = Path(tmp.name) / "qmp"
        server = socket.socket(socket.AF_UNIX)
        server.bind(str(path))
        server.listen(1)
        seen: list[dict] = []

        def run() -> None:
            with server, server.accept()[0] as conn, conn.makefile("rw") as stream:
                stream.write('{"QMP": {}}\n')
                stream.flush()
                for batch in [[{"return": {}}], *replies]:
                    seen.append(json.loads(stream.readline()))
                    stream.writelines(json.dumps(r) + "\n" for r in batch)
                    stream.flush()

        thread = threading.Thread(target=run, daemon=True)
        thread.start()
        self.addCleanup(thread.join, 5)
        return path, seen

    def test_unplug_waits_for_the_deleted_event(self):
        deleted = {"event": "DEVICE_DELETED", "data": {"device": "stick", "path": "/x"}}
        other = {"event": "DEVICE_DELETED", "data": {"path": "/x/child"}}
        path, seen = self.serve([[{"return": {}}, other, deleted]])

        qmp = Qmp(path)
        qmp.unplug("stick")

        self.assertEqual(seen[1], {"execute": "device_del", "arguments": {"id": "stick"}})
        self.assertNotIn("stick", qmp.events)

    def test_event_before_the_reply_counts(self):
        deleted = {"event": "DEVICE_DELETED", "data": {"device": "stick"}}
        path, _ = self.serve([[deleted, {"return": {}}]])

        Qmp(path).unplug("stick")

    def test_swap_happens_while_the_guest_is_stopped(self):
        path, seen = self.serve([[{"return": {}}]] * 3)

        with Qmp(path).frozen() as qmp:
            qmp.execute("device_del", id="stick")

        self.assertEqual([r["execute"] for r in seen[1:]], ["stop", "device_del", "cont"])

    def test_error_reply_raises(self):
        path, _ = self.serve([[{"error": {"class": "GenericError", "desc": "no such device"}}]])

        with self.assertRaisesRegex(QmpError, "device_del: no such device"):
            Qmp(path).unplug("stick")

    def test_slots_in_use(self):
        # A controller reset disables every slot, used or not.
        trace = "\n".join(
            [f"usb_xhci_slot_disable slotid {n}" for n in range(1, 65)]
            + ["usb_xhci_slot_enable slotid 1", "usb_xhci_slot_address slotid 1, port 1"]
            + ["usb_xhci_slot_enable slotid 2", "usb_xhci_slot_disable slotid 1"]
        )

        self.assertEqual(slots_in_use(trace), 1)
        self.assertEqual(slots_in_use(""), 0)


if __name__ == "__main__":
    unittest.main()
