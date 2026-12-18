"""Unit tests for scripts/qemu_usb.py device argument builders (no QEMU needed)."""

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from qemu_usb import virt_xhci_usb_device_args  # noqa: E402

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


if __name__ == "__main__":
    unittest.main()
