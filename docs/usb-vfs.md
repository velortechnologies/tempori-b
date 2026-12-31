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
   `usbd` pid. A denied open replies `u64::MAX`. When `usbd` has no free message
   slot, the open waits.
7. When the device leaves, `usbd` sends `REMOVED | SDA_ID`. `usbinit` clears bit 16.
   vfsd then lists no `sda` and no sysfs device. An open is denied.
8. The next device starts again at step 2 with its own block count.

The shell waits for the first peer check at most 4 s. A slow or broken disk does not
stop the boot. A failed check prints `usbinit: peer read failed` and the registry stays.

An endpoint does not grant controller access. The client talks to `usbd` only.

### Block requests

After `OPEN` `usbd` creates one shared page and sends its handle to the client.
The client then sends one request word at a time. `usbd` answers each with one reply word.

| Word | Bits 63:56 | Bits 47:40 | Bits 31:0 |
|---|---|---|---|
| Request `Read` | op 1 | block count | LBA |
| Request `Write` | op 2 | block count | LBA |
| Request `Flush` | op 3 | 0 | 0 |
| Request `Capacity` | op 4 | 0 | 0 |
| Reply | status | 0 | byte count |

- `Read` and `Write` move 1 to 8 blocks of 512 bytes through the page.
- `Flush` moves the write cache of the device to the medium.
- `Capacity` stores the block count as a little-endian `u64` in the page.

| Status | Meaning |
|---|---|
| `Ok` (0) | The byte count shows what the request moved |
| `Io` (1) | The device or the bus failed |
| `Range` (2) | The range ends after the last block. The device got no command |
| `BadRequest` (3) | The word is not a valid request |
| `Gone` (4) | The disk of this session was unplugged |
| `Protected` (5) | The medium is write protected |

After a failed `Write` some blocks can hold the new data.

The words are in `userspace/block.rs` (`tempori::block`). They name no USB type.
`usbd` copies between the page and its own DMA pool. The page is not DMA memory,
so shared memory grants no DMA access. `usbd` owns the page. A client can exit in the
middle of a request without harm to `usbd`.

### Client

`tempori::blockdev::BlockDevice` is the client. The blocking calls split a large
buffer into requests:

```rust
let mut dev = BlockDevice::open(SDA_ID, deadline)?;
dev.read(lba, &mut buf, deadline)?;
dev.write(lba, &buf, deadline)?;
dev.flush(deadline)?;
```

A task that also waits for other events uses [`bpoll`](bpoll.md):

1. Start a request with `start_read`, `start_write` or `start_flush`.
2. Register `dev.fd()` for `READABLE`.
3. After the event call `finish`. It returns without a wait.

A session belongs to the disk that was present at `open`. After an unplug every
request gives `Gone`, also when another disk is already present. Close the device
and open it again.

`HANGUP` on the descriptor means that `usbd` ended. One request is in flight at a
time. Only the thread that opened the device can use it.

### Peer check

`blkread` uses this client and prints a line only after each compare:

| Line | Check |
|---|---|
| `blkread: /bird/dev/sda lba0 OK` | The markers at LBA 0 and 1 match |
| `blkread: page read via bpoll OK` | An 8-block read completed through bpoll |
| `blkread: range OK` | The last block reads. A read past it gives `Range` |
| `blkread: write OK` | 11 blocks at LBA 64 read back as written |
| `blkread: write protected OK` | `Protected`, and the blocks are unchanged |

The script compares the whole disk image after QEMU ends.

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

- `usbd` keeps at most 4 client sessions. The next client gets no reply, so its open times out.
- There is one node, `sda`. A second disk waits until the first one leaves.
- LBA is 32-bit (READ(10) and WRITE(10)): 2 TiB with 512-byte blocks.
- The tree shows the storage device only. Hub nodes and port status text are not published.
- Zero has no shell in its initrd. `just test-zero2w-usb-bot` checks its
  registry and peer. `just test-usb-vfs` runs the shell checks on `virt` only.
  `just test-usb-hotplug` covers unplug and replug on both.
- `usbd` is the storage class driver. It is a module, not a separate
  `usb-storage` process. See [`usb-usbd.md`](usb-usbd.md).

## Related

- Topology and QEMU: [`docs/usb.md`](usb.md)
- `usbd` internals: [`docs/usb-usbd.md`](usb-usbd.md)
- Lease and mapping: [`docs/usb-leases.md`](usb-leases.md)
