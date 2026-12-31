# USB host · QEMU profiles

Tempori-B USB host work uses an EL0 `usbd` on the Driver SDK, with a shared
**USB Host Controller API** and backends (`dwc2`, `xhci`). First applied class
is Mass Storage (BOT + SCSI). `usbd` serves the block node `/bird/dev/sda`
over IPC and shared memory, and vfsd serves `/bird/sys/usb`. See `docs/vfs.md`.

`usbd` internals: [`docs/usb-usbd.md`](usb-usbd.md). `/bird/dev` and `/bird/sys`
paths: [`docs/usb-vfs.md`](usb-vfs.md). Kernel and SDK lease (`Device::Usb0`,
DMA pool, IRQ, register mapping): [`docs/usb-leases.md`](usb-leases.md).

## Smoke disk image

```sh
just usb-image
# → target/usb-smoke.img  (8 MiB raw; known markers at LBA 0 and 1)
```

Markers are stable strings in `scripts/qemu_usb.py` (`TEMPORI-USB-SECTOR0` /
`TEMPORI-USB-SECTOR1`). A passing BOT `READ(10)` of LBA 0 must match that prefix
byte-for-byte.

## Profile A — Zero 2 W stand-in (DWC2)

Machine: `raspi3ap` (onboard `dwc2-usb`, fixed 512 MiB). Full notes:
[`docs/zero2w.md`](zero2w.md).

```sh
just test-usb-qemu              # topology probe (paused)
USB_HUB=1 just test-usb-qemu    # storage behind usb-hub
just qemu-zero2w-usb            # interactive monitor
```

Helpers: `scripts/qemu-zero2w-usb.py`, `zero2w_usb_device_args` in `scripts/qemu_usb.py`.

Zero HAL on QEMU `raspi3ap` is in-tree (`kernel/src/hal/rpi_zero2w/`).
`just test-zero2w-usb-bot` runs `usbinit`, `usbd` and `blkread` on the DWC2 and
reads LBA 0. `USB_ATTACH=1 just test-zero2w` can assert HPRT0 ConnSts.
Zero BOT behind a hub is out of scope (needs DWC2 split transactions).

## Profile B — Pi 4 / VL805 stand-in (xHCI)

Machine: `virt,gic-version=3` with `-device qemu-xhci`. The kernel reads the
PCI host bridge (ECAM, MMIO range, `interrupt-map`) from the DTB and maps it at
boot. See [`docs/usb-leases.md`](usb-leases.md). VL805 quirks and BCM2711 PCIe
are Pi 4 lab work (`docs/pi4.md`).

```sh
just usb-image
just test-usb-virt              # topology probe (paused; info usb → MSD)
USB_HUB=1 just test-usb-virt    # storage behind usb-hub
just test-usb-e2e               # virt + DWC2 probes + break-check + BOT markers
just boot-usb-virt              # interactive monitor (paused)
USB_XHCI=1 ./run-bird smp=2 user=usb   # usbinit grants Usb0; usbd registers /bird/dev/sda
just test-usb-xhci-ops            # greps usbd: xhci caps + usbd: xhci run
just test-usb-bot                 # requires blkread: /bird/dev/sda lba0 OK
just test-usb-bot-hub             # USB_HUB=1; same behind usb-hub
just test-usb-vfs                 # shell: ls /bird/dev, sysfs values, writes, no-storage break-check
just test-usb-hotplug             # device_del and device_add over QMP: root port, hub, empty start, slow start, withdrawn shell request, Zero
just test-usb-guest               # virt direct, hub port 1 and 3, Zero, then test-usb-vfs and test-usb-hotplug
# or: USB_XHCI=1 python3 scripts/qemu-boot.py smp=2 user=usb
# or: ./run-bird --usb-xhci
```

Helpers: `scripts/qemu-virt-xhci-usb.py`, `scripts/qemu-usb-e2e.py`,
`virt_xhci_usb_device_args` in `scripts/qemu_usb.py`. Default `./run-bird` /
`qemu-boot.py` attach no USB device unless `USB_XHCI=1` or `--usb-xhci` is set.

Manual (paused topology):

```sh
IMG=target/usb-smoke.img
qemu-system-aarch64 -M virt,gic-version=3 -cpu cortex-a72 -m 256 \
  -nographic -serial null -monitor stdio -S \
  -device qemu-xhci,id=xhci \
  -drive if=none,id=usbstick,format=raw,file=$IMG,readonly=on \
  -device usb-hub,bus=xhci.0,port=1,id=usbhub0 \
  -device usb-storage,bus=xhci.0,port=1.1,drive=usbstick,id=usbmsd0
```

## Env knobs

| Env | Effect |
|---|---|
| `QEMU_AARCH64` | Path to `qemu-system-aarch64` |
| `USB_IMAGE` | Override smoke raw image path |
| `USB_HUB=1` | Insert `usb-hub` before `usb-storage` |
| `USB_RW=1` | Attach the stick read-write (default readonly) |
| `USB_XHCI=1` | Opt-in: attach `qemu-xhci` + `usb-storage` on `./run-bird` / `qemu-boot.py` |
| `USB_NO_STORAGE=1` | Attach the controller only (break-check) |
| `USB_HUB_PORT=1..8` | Hub port of the storage device |
| `USB_QMP=PATH` | Open a QMP socket at `PATH` for `device_del` and `device_add` |
| `USB_TRACE=PATH` | Write the xHCI slot trace to `PATH` |
| `TEMPORI_USB_HOLD=1` | `usbinit` starts a client that keeps `/bird/dev/sda` open, and one that exits during a read (hotplug test) |
| `TEMPORI_SLOW_CONSOLE=1` | The PID 0 supervisor serves some shell requests after 6 s, later than the 5 s limit of the shell (hotplug and unified tests) |

## Debug

- DWC2 / raspi USB: QEMU monitor `info usb`, `info qtree`
- xHCI: add `-trace "usb_xhci*"` on `virt` when driving the guest controller
