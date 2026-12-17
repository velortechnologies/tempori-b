# USB host · EL0 `usbd` + xHCI bring-up

Shared **USB Host Controller API**, `usbinit` supervisor (`user=usb`), and
`usbd` that binds `Device::Usb0`, then on XhciPci programs rings and Run/Stop.
Enumeration / BOT READ(10) are **not** done.

## Layout

```
userspace/usb/          Host Controller API + class types (library)
  hc.rs                 port reset, EP0 control, bulk IN/OUT, completion
  bot.rs                CBW/CSW + SCSI READ(10); markers TEMPORI-USB-SECTOR*
  hub.rs                Hub descriptor / port status bits (no live traffic)
  vfs_names.rs          /bird/dev + /bird/sys path constants (see usb-vfs.md)
  xhci.rs               TRB / ERST / cap helpers + DMA pool offsets
userspace/usbinit/      grants Usb0 → /sbin/usbd (Driver SDK ENABLE=1)
userspace/usbd/         EL0 USB host daemon
  main.rs               map pool → UsbHost::bind → Xhci::bring_up | DWC2 stub
  xhci.rs               halt/reset, DCBAAP/CRCR/ERST, Run/Stop, PORTSC read
  dwc2.rs               DWC2 HC trait stub (MMIO base 0x3f980000)
```

Class drivers (`usb-storage`, …) sit above `usbd` later. QEMU profiles:
[`docs/usb.md`](usb.md). Lease ops: [`docs/usb-leases.md`](usb-leases.md).
VFS path sketch: [`docs/usb-vfs.md`](usb-vfs.md).

## Grant and bind

`./run smp=2 user=usb` boots `/sbin/usbinit`, which:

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
- **Dwc2** — catalogue only; host channels not programmed; local HC stub.
- **No grant** — `bind` returns 8; local `Dwc2` HC stub.

## Remaining gaps (block guest BOT READ)

1. **Port reset / Enable Slot / Address Device / Configure Endpoint**.
2. **Doorbell + transfer/event completion** (MSI/ITS still missing; poll later).
3. **BOT READ(10)** of LBA 0 → `TEMPORI-USB-SECTOR0` — explicit TODO in usbd.
4. **DWC2 host channels** on Zero / `raspi3ap`.

## Build / pack / probe

```sh
cargo test -p tempori --manifest-path userspace/Cargo.toml
USB_XHCI=1 ./run smp=2 user=usb
just test-usb-xhci-ops   # greps usbd: xhci caps + usbd: xhci run
```

Aggregate host topology smoke: `just test-usb` (optional Zero HAL:
`USB_TEST_ZERO2W=1`).
