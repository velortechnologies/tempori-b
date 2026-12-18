# USB host leases · Driver SDK

Extends the exclusive Device grant path (`Device::Usb0`) used by UART, fw_cfg
and VirtIO. One controller lease per process; the supervisor grants before
resume. No EL0-supplied physical addresses, IOVA or IRQ numbers.

See also [drivers](drivers.md), [usb](usb.md), [network](network.md) (VirtIO DMA).

## Grant

```text
tempori::driver::grant(pid, Device::Usb0)?;
```

The USB smoke profile (`user=usb`) grants Usb0 before resume.
The controller lease is exclusive. See `userspace/usbinit/main.rs`.

## Bind and DMA pool

`UsbHost::bind` takes a private DMA pool handle. Use `bus_addr` for
device-visible addresses, `window_count` and `window` for discovery,
and `map` for EL0 device registers. This trusted driver has no IOMMU
isolation. Do not retain register pointers beyond the lease.

On QEMU virt the PCI host bridge is discovered from the DTB. See
`kernel/src/hal/qemu_virt/pci.rs` for xHCI BAR and INTx routing.
The Zero emulation fixture uses the DWC2 core window.

## IRQ and reset

`wait` takes an absolute deadline. Service the controller before
`ack` re-arms the interrupt line. Reset and exit mask the line and
attempt to halt the mapped controller before releasing resources.
A halt timeout quarantines the DMA pool and blocks rebinding.

## SVC 26 ops (Usb0 owner)

| Op | Role |
|---|---|
| 100 | `grant(pid, Usb0=4)` |
| 0x2600 | bind pool and return backend id |
| 0x2601 | window count |
| 0x2602 | window info |
| 0x2603 | map controller window |
| 0x2605 | bus address |
| 0x2606 | wait for event |
| 0x2607 | reset and unbind |
| 0x2608 | acknowledge event |

See [syscall map](syscalls.md). 0x2604 is reserved.

Errors match the Driver SDK: 2 busy, 3 bad argument, 5 device, 6 timeout,
8 denied, 12 no frames.

## Coverage

Run `just test-usb-guest` for emulated xHCI (direct and two hub ports)
and DWC2 sector reads. [Zero 2 W](zero2w.md) board support is **BROKEN**.
[VFS publication](usb-vfs.md) is a serial stub.
