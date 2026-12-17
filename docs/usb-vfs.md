# USB · `/bird/dev` and `/bird/sys` path sketch

USB Mass Storage and hub state should appear under the same trees as other
EL0 devices (`docs/vfs.md`). This document names the **exact** paths for the
first QEMU smoke; live vfsd nodes are not registered yet.

Path string constants (and unit tests) live in
`userspace/usb/vfs_names.rs`.

## devfs — block node

| Path | Meaning |
|---|---|
| `/bird/dev/sda` | First USB Mass Storage LUN (BOT). Smoke: guest `READ(10)` of LBA 0 must match `TEMPORI-USB-SECTOR0` from `scripts/qemu_usb.py`. |

Device nodes are typed endpoints (not `cat`-able files), same model as
`/bird/dev/i2c0` / `/bird/dev/gpio0`. A future `usbd` or `usb-storage`
process will `REGISTER` an id into the userspace registry; vfsd will list
`sda` once that id is mapped. Until then the path is reserved by convention.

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

## What is not wired

- vfsd `Dev` / `Sys` backends do **not** list these names yet (no USB
  registry bit, no sysfs metric keys).
- No OPEN/REGISTER id is assigned for `sda`.
- Hub port status text under `/bird/sys/usb/…` waits on control transfers
  (`userspace/usb/hub.rs` types only).

## Related

- Topology / QEMU: [`docs/usb.md`](usb.md)
- EL0 `usbd` + HC stubs: [`docs/usb-usbd.md`](usb-usbd.md)
- Lease / MMIO: [`docs/usb-leases.md`](usb-leases.md)
