# USB host leases · Driver SDK

`Device::Usb0` extends the exclusive Device grant path used by UART, fw_cfg and
VirtIO. One controller lease per process. The supervisor grants before resume.
EL0 never supplies a physical address, an IOVA or an IRQ number.

See also [drivers](drivers.md), [usb](usb.md), [network](network.md).

## Grant

```text
tempori::driver::grant(pid, Device::Usb0)?;
```

This needs the Driver SDK profile (`user=usb` sets it). A process holds at most
one of UART1, FwCfg, Virtio0 and Usb0.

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

Op 135 maps the controller window into the lease owner as EL0 Device memory
(`Regs` in the SDK). `usbd` reads and writes registers directly. The old SVC
register read and write are retired (op 136 returns error 8).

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

- Op 138 `wait` sleeps until the controller IRQ or the deadline.
- Op 140 `ack` clears the event and re-arms the line.
- **virt:** qemu-xhci asserts PCI INTx. The DTB `interrupt-map` gives the SPI
  (observed INTID 37). The line is level-sensitive. MSI and the GIC ITS are not used.
- **Zero:** the DWC2 raises ARMCTRL GPU IRQ 9. The BCM2836 GPU interrupt
  routing register steers it to the `usbd` core (INTID 73).

## Release and reset

Lease release halts the controller before the pool returns to the allocator.
xHCI clears Run/Stop and waits for `HCH`. DWC2 disables the channels, clears
`DMA_EN` and soft resets the core. A timeout poisons the pool and the existing
quarantine path keeps it. Boot prints `usb: hc halted` after a clean halt.

## SVC 26 ops (Usb0 owner)

| Op | Role |
|---|---|
| 100 | `grant(pid, Usb0=4)` |
| 132 | `bind(pool_token)` returns the backend id |
| 133 | window count |
| 134 | window info (size, kind, flags) |
| 135 | map the controller window as EL0 Device memory |
| 136 | retired, returns 8 |
| 137 | `bus_addr(offset, len)` from `dma-ranges` |
| 138 | wait for the IRQ (absolute ns) |
| 139 | reset or unbind |
| 140 | ack the IRQ |

Errors follow the Driver SDK: 2 busy, 3 bad argument, 5 device, 6 timeout,
8 denied, 12 no frames.

## Limits

- No IOMMU and no cache maintenance. QEMU is coherent.
- INTx only. No MSI and no ITS.
- Unplug handling is not implemented.
- Zero BOT behind a hub is out of scope.
- `just test` never uses `Usb0`.

Related: [`usb-usbd.md`](usb-usbd.md), [`zero2w-el0.md`](zero2w-el0.md).
