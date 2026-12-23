#!/usr/bin/env python3
"""I2C1 of the Zero 2 W on QEMU ``raspi3ap``: lease, interrupt line and driver on every core.

The interrupt is GPU IRQ 53, in the second ARMCTRL bank. An EEPROM stands in for the device.
"""

import os
from importlib import import_module

os.environ["TEMPORI_BOARD"] = "zero2w"
from board import run_bird  # noqa: E402

capture = import_module("smp-pair").capture
MARKERS = (
    "i2ccheck: lease rules OK",
    "i2ccheck: bpoll line on CPU1..3 OK",
    "i2ccheck: i2cd on CPU1..3 OK",
)

if __name__ == "__main__":
    args = run_bird("smp=4 dynroot=/sbin/i2ccheck drivers=header")
    out = capture(args, MARKERS[-1].encode())
    missing = [m for m in MARKERS if m not in out]
    if missing:
        raise SystemExit(f"missing {missing}\n{out[-1600:]}")
    print("zero2w i2c: lease, bpoll and driver on CPU1..3 OK")
