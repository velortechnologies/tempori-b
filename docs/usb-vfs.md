# USB · `/bird/dev` and `/bird/sys` path sketch

USB Mass Storage and hub state should appear under the same trees as other
EL0 devices (`docs/vfs.md`). This document names the **exact** paths for the
first QEMU smoke.

Path string constants (and unit tests) live in
`tempori-usb/src/vfs_names.rs`. After BOT READ(10) succeeds, `usbd` prints the
controller and `sda` paths plus `usbd: vfs published` (serial stub until a real
REGISTER path exists).

## devfs — block node

| Path | Meaning |
|---|---|
| `/bird/dev/sda` | First USB Mass Storage LUN (BOT). Smoke: guest `READ(10)` of LBA 0 must match `TEMPORI-USB-SECTOR0` from `scripts/qemu_usb.py`. |

Device nodes are typed endpoints (not `cat`-able files), same model as
`/bird/dev/i2c0` / `/bird/dev/gpio0`. A future `usbd` or `usb-storage`
process will `REGISTER` an id into the userspace registry; vfsd will list
`sda` once that id is mapped. Until then the path is reserved by convention
and echoed on the usbd serial line after BOT OK.

## sysfs — USB tree

| Path | Meaning |
|---|---|
| `/bird/sys/usb` | USB introspection root |
| `/bird/sys/usb/controllers` | Bound host controllers |
| `/bird/sys/usb/controllers/0` | First HC (`XhciPci` or `Dwc2`) |
| `/bird/sys/usb/devices` | Enumerated devices |
| `/bird/sys/usb/devices/usb1` | Root hub on controller 0 |
| `/bird/sys/usb/devices/usb1-1` | First downstream hub (`USB_HUB=1` → QEMU `usb-hub`) |
| `/bird/sys/usb/devices/usb1-1.1` | Mass Storage behind that hub port |

Without a hub, storage may sit directly on the root hub
(`/bird/sys/usb/devices/usb1-1` as the MSD). Naming follows a Linux-like
`usbN-…` topology string so hub vs direct attach stays readable in smoke
logs; Tempori does not implement Linux sysfs.

vfsd `Sys` lists a **stub** tree under `/bird/sys/usb/…` (text leaf `stub`) so
`ls` / open of those paths succeeds when vfsd is mounted. Values are not live
HC state yet.

## What is not wired

- No OPEN/REGISTER id is assigned for `sda` in `devinit` / `devfs`.
- Hub port status text under `/bird/sys/usb/…` waits on control transfers
  (`tempori-usb/src/hub.rs` types only).
- `user=usb` does not mount vfsd; the serial `usbd: vfs published` line is the
  guest-visible assertion until a unified init profile wires both.

## Related

- Topology / QEMU: [`docs/usb.md`](usb.md)
- EL0 `usbd` + HC stubs: [`docs/usb-usbd.md`](usb-usbd.md)
- Lease / MMIO: [`docs/usb-leases.md`](usb-leases.md)
