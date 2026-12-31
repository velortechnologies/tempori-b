# USB · `/bird/dev` and `/bird/sys`

USB Mass Storage appears under the same trees as other EL0 devices
(`docs/vfs.md`). `usbd` registers `/bird/dev/sda`. vfsd serves `/bird/sys/usb`
from live values.

Path constants and their unit tests live in `tempori-usb/src/vfs_names.rs`.
The test `docs_usb_vfs_lists_all_paths` fails when this page misses a path.

## devfs: block node

| Path | Meaning |
|---|---|
| `/bird/dev/sda` | First USB Mass Storage LUN (Bulk-Only). A typed endpoint, not a `cat`-able file. |

`sda` has the fixed id `SDA_ID` (48) in `userspace/devfs.rs`.
`block_instance("/bird/dev/sda")` maps the path to that id.

### Registration

The `user=usb` profile has three roles:

| Process | Role |
|---|---|
| `usbinit` | Supervisor and registry. Grants `Usb0` to `usbd`. |
| `usbd` | Owns the controller. Serves the block endpoint. |
| `blkread` | Peer client. Never holds `Usb0`. |

The flow follows the `devinit` pattern:

1. `usbinit` spawns `usbd` held, grants `Usb0` and resumes it.
2. `usbd` finishes enumeration and the Bulk-Only probe.
3. Only then `usbd` sends `REGISTER | SDA_ID`. Three info words follow:
   block count, block length, and `backend | speed << 8 | route << 16`.
4. If the bus has no storage interface, `usbd` sends `NO_DEVICE` instead.
   `usbinit` prints `usbinit: no /bird/dev/sda`.
5. `usbinit` sets bit 16 of the devfs bit mask (bridge code 40). vfsd then lists `sda`.
6. A client sends `OPEN | SDA_ID` to its supervisor. `usbinit` replies with the
   `usbd` pid. A denied open replies `u64::MAX`.

An endpoint does not grant controller access. The client talks to `usbd` only.

### Block requests

After `OPEN` the client creates one shared page and sends the handle to `usbd`.
It then sends one request word per read. `usbd` answers with one reply word.

| Word | Layout |
|---|---|
| Request `Read` | op 1 in bits 63:56, block count in bits 47:40, LBA in bits 31:0 |
| Reply | status in bits 63:56, byte count in bits 31:0 |

A request holds 1 to 8 blocks (one 4 KiB page). Status codes: `Ok`, `Io`,
`Range`, `BadRequest`, `Gone`. The code is in `tempori-usb/src/block.rs`.

`usbd` reads into its own DMA pool. It copies the data into the shared page.
The page is not DMA memory, so shared memory grants no DMA access.

`blkread` reads LBA 0 and compares the bytes with `TEMPORI-USB-SECTOR0` itself.
It prints `blkread: /bird/dev/sda lba0 OK` only after the compare.

## sysfs: USB tree

| Path | Meaning |
|---|---|
| `/bird/sys/usb` | USB root |
| `/bird/sys/usb/controllers` | Bound host controllers |
| `/bird/sys/usb/controllers/0` | Reads `xhci` or `dwc2` |
| `/bird/sys/usb/devices` | Lists the storage device |
| `/bird/sys/usb/devices/usb1-<port>` | Storage on a root port |
| `/bird/sys/usb/devices/usb1-<port>.<hub port>` | Storage behind a hub |
| `.../blocks` | Block count (number) |
| `.../block_len` | Block length in bytes (number) |

The device name uses the prefix `usb1-`. vfsd builds the name from the live
port numbers. Without storage, `devices` is empty and `controllers/0` fails to open.

vfsd asks `usbinit` for the values through the bootctl bridge:

| Code | Value |
|---|---|
| 40 | devfs bit mask (bit 16 = `sda`) |
| 176 | Backend: 1 = xHCI, 2 = DWC2, 0 = none |
| 177 | `port | hub port << 8` |
| 178 | Block count |
| 179 | Block length |

## Limits

- `usbd` serves one client session at a time. Requests are read-only.
- The tree shows the storage device only. Hub nodes and port status text are not published.
- Zero has no shell in its initrd. `just test-zero2w-usb-bot` checks its
  registry and peer. `just test-usb-vfs` runs the shell checks on `virt` only.
- `usbd` is the storage class driver. It is a module, not a separate
  `usb-storage` process. See [`usb-usbd.md`](usb-usbd.md).

## Related

- Topology and QEMU: [`docs/usb.md`](usb.md)
- `usbd` internals: [`docs/usb-usbd.md`](usb-usbd.md)
- Lease and mapping: [`docs/usb-leases.md`](usb-leases.md)
