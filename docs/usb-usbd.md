# USB host · EL0 `usbd` + xHCI bring-up

Shared **USB Host Controller API**, `usbinit` supervisor (`user=usb`), and
`usbd` that binds `Device::Usb0`, then on XhciPci programs rings, Run/Stop,
port reset, Address Device, Configure Endpoint, and BOT READ(10) LBA0 against
`TEMPORI-USB-SECTOR0` (success banner: `usbd: bot sector0 OK`).

## Layout

```
tempori-usb/          Host Controller API + class types (library)
  hc.rs                 port reset, EP0 control, bulk IN/OUT, completion
  bot.rs                CBW/CSW + SCSI READ(10); markers TEMPORI-USB-SECTOR*
  hub.rs                Hub descriptor / port status bits (no live traffic)
  vfs_names.rs          /bird/dev + /bird/sys path constants (see usb-vfs.md)
  xhci.rs               TRB / ERST / cap helpers + DMA pool offsets
userspace/usbinit/      grants Usb0 → /sbin/usbd (Driver SDK ENABLE=1)
userspace/usbd/         EL0 USB host daemon
  main.rs               map pool → UsbHost::bind → Xhci::bring_up | Dwc2::bring_up
  xhci.rs               halt/reset, Run/Stop, port PED, Address Device, BOT READ(10)
  dwc2.rs               DWC2 host channels (HPRT0 + control/bulk DMA) + BOT READ(10)
```

Class drivers (`usb-storage`, …) sit above `usbd` later. QEMU profiles:
[`docs/usb.md`](usb.md). Lease ops: [`docs/usb-leases.md`](usb-leases.md).
VFS path sketch: [`docs/usb-vfs.md`](usb-vfs.md).

## Grant and bind

`./run-bird smp=2 user=usb` boots `/sbin/usbinit`, which:

```text
tempori::driver::grant(usbd_pid, Device::Usb0)?;
resume(usbd_pid)?;
```

`usbd` then:

```text
let pool = shm::create(USB_POOL_PAGES)?;
let va = pool.map(Access::ReadWrite)?; // required before bind (dma_owner)
let host = UsbHost::bind(pool)?;
// XhciPci + USB_XHCI=1: Xhci::bring_up → usbd: xhci caps / usbd: xhci run
```

- **XhciPci** — qemu-virt: BAR0 live after bind; bring-up sets Run bit.
- **Dwc2** — Zero / raspi3ap: mediated MMIO + host-channel DMA; BOT on
  `usb-storage` (`just test-zero2w-usb-bot`). Completions polled (no USB IRQ).
- **No grant** — `bind` returns 8; local `StubDwc2` HC stub.

## Remaining gaps

1. **MSI/ITS** — event ring is **polled** (`sleep_until`); no IRQ wake.
2. **Hub / USB_HUB=1** — guest detects Hub class on root port, powers/resets hub
   port 1, Addresses MSC with route string, then same BOT READ(10)
   (`just test-usb-bot-hub`).
3. **Scratchpads > 0** — collide with BOT pool pages; qemu-xhci is 0.
4. **DWC2 USB IRQ → EL0 wait** — channels poll `HCINT`; BCM2836 local IRQ not
   wired to `UsbHost::wait` yet ([`docs/usb-leases.md`](usb-leases.md)).
5. **Live vfs REGISTER** for `/bird/dev/sda` — after BOT OK, usbd prints
   `usbd: vfs published` plus path strings; vfsd `Sys` lists `/bird/sys/usb/…`
   stubs.

## Build / pack / probe

```sh
cargo test -p tempori --manifest-path userspace/Cargo.toml
USB_XHCI=1 ./run-bird smp=2 user=usb
just test-usb-xhci-ops   # greps usbd: xhci caps + usbd: xhci run
just test-usb-bot        # greps usbd: bot sector0 OK (root-port)
just test-usb-bot-hub    # same with USB_HUB=1
just test-zero2w-usb-bot # raspi3ap DWC2 BOT → usbd: bot sector0 OK
```

Aggregate host topology smoke: `just test-usb` (optional Zero HAL:
`USB_TEST_ZERO2W=1`).
