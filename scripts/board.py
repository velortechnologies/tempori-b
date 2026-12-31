"""Board of the smoke tests: QEMU ``virt``, or the Zero 2 W with ``TEMPORI_BOARD=zero2w``.

``run-bird`` reads the same variable, so every script boots the board that it checks.
"""

from __future__ import annotations

import os
from dataclasses import dataclass

from qemu_zero2w import RAM_BYTES


@dataclass(frozen=True)
class Board:
    name: str
    cores: int
    usb_controller: str
    # First MiB of RAM, and the sizes of the accounting test with their reserved top pages.
    ram_base_mib: int
    ram_cases: tuple[tuple[int, int], ...]
    # Most roles that leave the two shared cores of the dynamic test.
    dynamic: str

    @property
    def reserved(self) -> str:
        """All cores, with core 2 isolated and core 3 dedicated."""
        return f"smp={self.cores} isolated=2 dedicated=3"

    def usb_env(self, *, storage: bool) -> dict[str, str]:
        """Environment that boots the board with its USB controller, with or without a stick."""
        if self.usb_controller == "dwc2":
            # The controller is part of the board.
            return {"USB_ATTACH": "1" if storage else "0"}
        return {"USB_XHCI": "1"} if storage else {"USB_XHCI": "1", "USB_NO_STORAGE": "1"}


BOARDS = {
    board.name: board
    for board in (
        Board(
            "virt",
            cores=8,
            usb_controller="xhci",
            ram_base_mib=1024,
            ram_cases=((48, 0), (64, 0), (129, 0), (129, 2), (512, 0), (1025, 0), (2048, 0), (3072, 0)),
            dynamic="smp=8 isolated=2 dedicated=3",
        ),
        Board(
            "zero2w",
            cores=4,
            usb_controller="dwc2",
            ram_base_mib=0,
            ram_cases=((RAM_BYTES >> 20, 0), (RAM_BYTES >> 20, 2)),
            dynamic="smp=4 dedicated=3",
        ),
    )
}


def by_name(name: str | None) -> Board:
    try:
        return BOARDS[name or "virt"]
    except KeyError:
        raise SystemExit(f"TEMPORI_BOARD={name}: use {', '.join(BOARDS)}") from None


def run_bird(words: str) -> list[str]:
    """Command line that boots the selected board with these boot arguments."""
    return ["./run-bird", *words.split()]


BOARD = by_name(os.environ.get("TEMPORI_BOARD"))
