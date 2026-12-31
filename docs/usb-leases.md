# USB host leases · Driver SDK

`Device::Usb0` extends the exclusive Device grant path used by UART, fw_cfg and
VirtIO. One controller lease per process. The supervisor grants before resume.
EL0 never supplies a physical address, an IOVA or an IRQ number.

See also [drivers](drivers.md), [usb](usb.md), [network](network.md).

## Grant

```text
tempori::driver::grant(pid, Device::Usb0)?;
```

The USB profile (`user=usb`) grants Usb0 before resume. The lease is
exclusive: a process holds at most one of UART1, FwCfg, Virtio0 and Usb0.
See `userspace/usbinit/main.rs`.

## Bind, pool and bus addresses

```text
let pool = shm::create(USB_POOL_PAGES)?;
let va = pool.map(Access::ReadWrite)?;  // before bind
let host = UsbHost::bind(pool)?;        // backend id
let bus = host.bus_addr(0, 4096)?;      // address the controller sees
```

The kernel pins the pool. `bus_addr` returns the bus address of a page-aligned
span. The kernel reads the `/soc` `dma-ranges` window from the boot DTB and
translates the pool once at bind (`DmaRange::to_bus`). On `virt` the window is
identity. On Zero the window is the GPU bus alias. Zero bind fails with
`usb: no dma-ranges` when the DTB has no window.

## Resource catalogue

| Backend | Window | Board |
|---|---|---|
| `XhciPci` (1) | PCI BAR0, size from the BAR | `virt` |
| `Dwc2` (2) | core at `0x3f98_0000`, 64 KiB | `rpi-zero2w` |

`window_count` and `window(i)` publish the closed catalogue.

## Register mapping

`USB_MAP` maps the controller window into the lease owner as EL0 Device memory
(`Regs` in the SDK). `usbd` reads and writes registers directly. The old SVC
register read and write are retired. Do not keep register pointers after
the lease ends.

## Trust model

There is no IOMMU. `usbd` writes bus addresses into TRBs and `HCDMA`, so the
owner can make the controller read or write any RAM. `Usb0` is a trusted-DMA
lease. Mediating register access never gave DMA safety.

Shared memory does not grant DMA. A peer gets data through a copy by `usbd`.

## PCI for qemu-xhci

qemu-xhci is a PCI device. With `-kernel` no firmware assigns BARs.

- The kernel reads the `pci-host-ecam-generic` node from the DTB: ECAM window,
  first 32-bit MMIO range and `interrupt-map`.
- It maps the bus-0 ECAM block and the MMIO block at boot.
- Bind sizes BAR0 with an all-ones probe, places it in the MMIO range and sets MEM and BusMaster.
- The default `virt` machine works. No `highmem-ecam=off` flag is needed.

Code: `hal/qemu_virt/pci.rs`, `primary/dynamic/usb.rs`.

## IRQ

- `USB_WAIT` sleeps until the controller IRQ or the absolute deadline.
- `USB_ACK` re-arms the line. Service the controller before the ack.
- **virt:** qemu-xhci asserts PCI INTx. The DTB `interrupt-map` gives the SPI
  (observed INTID 37). The line is level-sensitive. MSI and the GIC ITS are not used.
  The line goes to the `usbd` core.
- **Zero:** the DWC2 raises ARMCTRL GPU IRQ 9 (INTID 73). Core 1 takes all GPU
  interrupts and sends mail to the `usbd` core. See [`zero2w.md`](zero2w.md#device-interrupts).
- Only bind and `USB_ACK` unmask the line. `USB_WAIT` does not, because a handler
  on another core can be active.

## Release and reset

Lease release halts the controller before the pool returns to the allocator.
xHCI clears Run/Stop and waits for `HCH`. DWC2 disables the channels, clears
`DMA_EN` and soft resets the core. A timeout poisons the pool and the existing
quarantine path keeps it. Boot prints `usb: hc halted` after a clean halt.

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

Errors follow the Driver SDK: 2 busy, 3 bad argument, 5 device, 6 timeout,
8 denied, 12 no frames.

## Limits

- No IOMMU and no cache maintenance. QEMU is coherent.
- INTx only. No MSI and no ITS.
- The lease covers the controller, not a device. An unplug does not end it.
  See [`usb-usbd.md`](usb-usbd.md#hotplug).
- Zero BOT behind a hub is out of scope.
- `just test` never uses `Usb0`.

## Coverage

Run `just test-usb-guest` for emulated xHCI (direct and two hub ports),
DWC2 sector reads, the `/bird/dev/sda` peer read ([usb-vfs](usb-vfs.md)) and hotplug.
[Zero 2 W](zero2w.md) board support is **BROKEN**.

Related: [`usb-usbd.md`](usb-usbd.md), [`zero2w-el0.md`](zero2w-el0.md).
