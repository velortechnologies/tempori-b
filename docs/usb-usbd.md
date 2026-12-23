# USB host · EL0 `usbd`

`usbd` is the EL0 USB host daemon. It owns one controller through the `Usb0`
lease. It enumerates the bus, runs the Bulk-Only storage class and serves the
block endpoint `/bird/dev/sda`.

## Layout

```
tempori-usb/            protocol logic, no MMIO, no SVC (host-tested)
  descriptor.rs           device and configuration walk, find_msd_bot, find_hub
  bot.rs                  CBW/CSW, SCSI commands, sector 0 marker
  msc.rs                  BulkTransport trait, Disk (probe, read, write, flush)
  hub.rs                  hub descriptor, port status, route_string
  hc.rs                   Host Controller API contract, DataToggle
  irq.rs                  complete_with, complete_after_irq
  session.rs              client sessions with the disk generation
  port.rs                 clear and re-read of write-1-to-clear change bits
  vfs_names.rs            /bird/dev and /bird/sys path constants
  xhci.rs, xhci/          TRBs, ext_caps (Supported Protocol), EventRing, ProducerRing
userspace/usbinit/      supervisor and registry (grants Usb0, answers vfsd)
userspace/usbd/         glue that touches registers
  main.rs                 map pool, bind, bring up the backend, serve
  xhci.rs, dwc2.rs        backends
  host.rs                 StorageHost: what the service needs from a backend
  enumerate.rs, log.rs    shared enumeration and log helpers
  irq.rs                  wait for the controller IRQ
  service.rs              block endpoint (REGISTER, sessions)
userspace/block.rs      request and reply words of the block endpoint
userspace/blockdev.rs   SDK client of a block endpoint
userspace/blkread/      peer client, never holds Usb0
```

Labels in the architecture diagram are roles. The storage class driver is a
module inside `usbd`. It is not a separate `usb-storage` process.

## Grant, map and bind

`./run-bird smp=2 user=usb` boots `/sbin/usbinit`. `usbinit` grants
`Device::Usb0` to a held `usbd` and resumes it. `usbd` then:

1. Creates and maps the DMA pool.
2. Calls `UsbHost::bind(pool)`. The kernel returns the backend.
3. Maps the controller registers as EL0 Device memory (`Regs`). It prints `usbd: regs mapped`.
4. Calls `Xhci::bring_up` or `Dwc2::bring_up`.

`usbd` writes to the controller with plain loads and stores. The kernel does
not mediate register access. See [`usb-leases.md`](usb-leases.md) for the trust model.

## Enumeration

### xHCI

1. Halt, reset, program the rings, set Run/Stop and `IMAN.IE`/`USBCMD.INTE`.
2. Read the Supported Protocol capabilities. Print the USB 3 and USB 2 port ranges.
   The parser keys on each capability port offset, not on list order.
3. Power every root port and wait up to 2 s for a first device. Later changes
   arrive as Port Status Change events with the port id.
4. USB 3 ports train first. They reset only if they stay down. USB 2 ports reset.
5. Enable Slot, Address Device, read the 8-byte device prefix, then correct the
   slot with Evaluate Context if EP0 max packet differs from the speed default.
6. Read the configuration descriptor. `find_msd_bot` gives the configuration
   value, the bulk endpoints, max packet and burst. Configure Endpoint.
7. A hub is walked port by port: power all ports, find connected ports, reset,
   address with `route_string`, select the storage interface.

### DWC2 (Zero, `raspi3ap`)

The core resets, the host port resets, and channels run control and bulk
transfers in DMA mode. The device descriptor prefix is read at address 0 with
max packet 8 before `SET_ADDRESS`. The configuration is parsed with the same helpers.
The bulk data toggle advances once per packet. The packet count comes from `HCTSIZ.PKTCNT`.

## Bulk-Only and SCSI

`tempori_usb::msc::Disk` drives the device over `BulkTransport`. Both backends
implement that trait. `StorageHost` in `usbd/host.rs` adds attach and detach.

- Bring-up: INQUIRY, a bounded TEST UNIT READY loop driven by the sense key,
  READ CAPACITY(10).
- Command rule (BOT 1.0 section 6.7): a data stall clears the halt and still reads the CSW.
  A CSW stall retries once. Every failed command ends in reset recovery. Otherwise the
  device could store the next CBW as data of the broken write.
- `read` and `write` check the range first. They split at `BulkTransport::max_transfer`.
  Both backends report 3072 bytes, so an 8-block request takes two commands.
- A command that passes with a residue or a short data stage gives `ShortTransfer`.
- Sense key DATA PROTECT gives `Protected`.
- `flush` sends SYNCHRONIZE CACHE(10). A device that rejects the command has no cache.
- QEMU reports UNIT ATTENTION after attach. One `usbd: msc sense retry` line
  comes before `usbd: msc ready blocks=16384 block=512`.

## IRQ completions

`usbd` blocks in `UsbHost::wait`. The controller IRQ wakes it. `tempori_usb::irq`
holds the loop (`complete_with`, `complete_after_irq`). The 2 s deadline is a
watchdog only. `usbd` prints `usbd: irq wakes=<n>` after bring-up.

- xHCI uses PCI INTx. The DTB `interrupt-map` gives the GIC SPI (level-sensitive).
  The wait polls the ring first, because an event can sit in the ring with `IMAN.IP` already clear.
- DWC2 uses ARMCTRL GPU IRQ 9. `HCINTMSK` keeps only `CHH`.

## Serving the block endpoint

After the storage interface is ready, `usbd` registers `sda`, prints
`usbd: registered sda` and `usbd: ready`, then serves up to 4 clients. One bpoll
loop waits for the controller IRQ, the registry and the clients. See
[`usb-vfs.md`](usb-vfs.md).

## Hotplug

`usbd` keeps running when a device leaves. It serves one disk at a time.

1. A connection change arrives as an IRQ. xHCI root ports report a Port Status
   Change event. A hub reports through its status change endpoint. DWC2 reports
   through `HPRT0`.
2. A transfer in flight ends at once with `ERR_GONE`. It does not wait for the watchdog.
   The hub endpoint is armed again after each report, also during a transfer. So a
   change on one hub port does not hide a later pull on another port.
   DWC2 masks the interrupt of the abandoned channel before it halts the channel.
   Otherwise the halt holds the level line, and `usbd` runs without end.
3. xHCI runs Disable Slot for the lost device. A lost hub takes its devices with it.
4. `usbd` prints `usbd: sda removed` and sends `REMOVED` to the registry.
5. A new connection must stay stable for 100 ms. Then `usbd` resets the port,
   enumerates the device and registers it again.

Each registered disk has a new generation. A client session keeps the generation
of its open. A session of an old generation gets `Gone`, also when a new disk is
already present. A device swap that leaves the port connected is still a change,
because the change bit counts and not the port level.

A device without a Bulk-Only interface is skipped. The next connected port is tried.

## Decision: no separate `usb-storage` process

The class driver stays a module of `usbd`. The block endpoint runs over IPC and
shared memory to a peer. A separate class process needs a submit and complete
protocol with buffer ownership during cancel. The architecture `roadmap` page
leaves this open: how endpoint grants and outstanding buffers survive disconnect.
This is a follow-up.

## Honest limits

- Stall recovery (Reset Endpoint, Set TR Dequeue Pointer, `CLEAR_FEATURE`, BOT
  reset) is unit-tested with a fake LUN and at TRB level. QEMU does not stall, so
  the guest never runs it.
- Evaluate Context is unit-tested at TRB level only. QEMU devices report EP0
  sizes equal to the speed default, so the mismatch path does not run.
- QEMU accepts any DWC2 data toggle. `just test-zero2w-usb-bot` checks the DATA0/DATA1
  sequence in a QEMU register trace instead. No real board has confirmed it.
- A TD may have at most 3 TRBs. None crosses the link TRB. A longer TD needs a
  chain bit on the link TRB.
- One disk and one hub at a time. A second disk waits until the first one leaves.
  A second hub is skipped. A hub behind a hub is not supported.
- Scratchpad buffers greater than 0 are not supported. `usbd` prints
  `usbd: xhci BOT blocked (scratchpads>0)`. qemu-xhci reports 0.
- xHCI uses INTx, not MSI or the GIC ITS.
- Zero BOT behind a hub needs DWC2 split transactions. It is out of scope.
- Hotplug runs in QEMU only. No real board has confirmed it.
- QEMU does not cancel the DWC2 packet in flight when the device leaves. It aborts at
  the next use of that channel. So no test plugs a Zero device after a pull in the
  middle of a transfer.

## Probes

```sh
just test-usb-guest      # virt direct, hub port 1 and 3, Zero, then test-usb-vfs and test-usb-hotplug
just test-usb-hotplug    # pull, swap and pull during a transfer: root port, hub, empty start, slow start, withdrawn shell request, Zero
just test-usb-vfs        # /bird/dev/sda, blkread, sysfs, writes, no-storage break-check
just test-usb-bot        # one virt BOT run
just test-zero2w-usb-bot # Zero DWC2 BOT with registry and peer
cargo test -p tempori-usb
USB_XHCI=1 ./run-bird smp=2 user=usb
```
