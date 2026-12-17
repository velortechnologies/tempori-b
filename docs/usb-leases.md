# USB host leases · Driver SDK

Extends the exclusive Device grant path (`Device::Usb0`) used by UART, fw_cfg
and VirtIO. One controller lease per process; the supervisor grants before
resume. No EL0-supplied physical addresses, IOVA or IRQ numbers.

See also [drivers](drivers.md), [usb](usb.md), [network](network.md) (VirtIO DMA).

## Grant

```text
tempori::driver::grant(pid, Device::Usb0)?;
```

Requires the Driver SDK profile (`user=drivers` / `drivers=virt`, `ENABLE=1`).
The net profile (`ENABLE=2`) remains VirtIO-only. Ownership is exclusive: a
process may hold at most one of UART1 / FwCfg / Virtio0 / Usb0.

## Bind and DMA pool

```text
let pool = shm::create(USB_POOL_PAGES)?;
let host = UsbHost::bind(pool)?; // backend = XhciPci on qemu_virt today
let bus = host.bus_addr(0, 4096)?; // identity PA on QEMU virt (no IOMMU)
let cap = host.read(0, 0)?;        // CAPLENGTH dword at BAR0+0 when live
```

The kernel pins a **private** 16-page SHM object for command/event/transfer
rings and device contexts. `bus_addr` resolves a page-aligned span to a bus
address; EL0 never learns an arbitrary PA. On QEMU `virt` DMA is coherent and
identity-mapped — not a general IOMMU API.

## Resource catalogue

| Backend | Window | Size | MMIO live on qemu_virt |
|---|---|---|---|
| `XhciPci` (1) | BAR0 composite (CAP/OP/RT/doorbell offsets) | from PCI size | **yes** after bind (see PCI below) |
| `Dwc2` (2) | core @ `0x3f98_0000` / 64 KiB | fixed | **yes** on `rpi-zero2w` kernel smoke (`usb_dwc2`); EL0 bind still blocked |

`window_count` / `window(i)` publish the closed catalogue. Bit41 of the window
word is `mmio_live`. Mediated `read`/`write` succeed for 4-byte aligned offsets
inside the programmed BAR once bind has completed PCI setup.

## PCI for qemu-xhci (QEMU-only)

VirtIO on this tree uses a **fixed** virtio-mmio base. qemu-xhci is a **PCI**
device (`1b36:000d`); with `-kernel` there is no firmware to assign BARs.

| Piece | Value / rule |
|---|---|
| Machine | `virt,gic-version=3,highmem-ecam=off` (USB scripts / `USB_XHCI=1`) |
| ECAM | `0x3f00_0000` (default high ECAM at `0x4010_0000_0000` is **not** mapped) |
| PCI MMIO window | `0x1000_0000` |
| BAR0 assignment | sized via all-ones probe, placed at `0x1000_0000`, MEM+BusMaster |
| Identity map | 2 MiB device blocks for ECAM + PCI MMIO (`hal/qemu_virt/mmu.rs`) |
| Code | `hal/qemu_virt/pci.rs` → Usb0 bind in `primary/dynamic/usb.rs` |

Without `highmem-ecam=off`, bind returns **5** (ECAM walk sees empty config).

## IRQ and reset

- `wait` uses the same absolute-ns sleep path as VirtIO. **No GIC ITS / MSI is
  wired for qemu-xhci yet**; the event latch stays clear until an MSI path lands.
- `reset` / process teardown soft-quiesce the lease (clear event, unpin). They
  **do not** halt the HC DMA engine via USBCMD.Run/Stop yet. A failed hard reset
  would quarantine the pool (VirtIO pattern); that path is reserved, not exercised.

## SVC 26 ops (Usb0 owner)

| Op | Role |
|---|---|
| 100 | `grant(pid, Usb0=4)` |
| 132 | `bind(pool_token)` → backend id (probes PCI BAR0) |
| 133 | window count |
| 134 | window info (size, kind, flags) |
| 135/136 | mediated MMIO read/write (live after bind) |
| 137 | `bus_addr(offset, len)` |
| 138 | wait (absolute ns) → event |
| 139 | reset / unbind |

Errors match the Driver SDK: 2 busy, 3 bad argument, 5 device, 6 timeout,
8 denied, 12 no frames.

## Gaps (honest)

1. **xHCI + BOT (QEMU virt)** — `user=usb` + `USB_XHCI=1` → port PED, Address
   Device, Configure Endpoint (QEMU MSD EP1 IN / EP2 OUT), BOT READ(10) LBA0
   → `usbd: bot sector0 OK` (`just test-usb-bot`). Event ring is polled.
2. **MSI → GIC ITS** — no IRQ wake; usbd polls the event ring with `sleep_until`.
3. **Hub / USB_HUB=1** — hub walk + route string; `just test-usb-bot-hub`.
4. **DWC2 EL0 on `rpi-zero2w`** — kernel smoke publishes the live catalogue and
   mediated GSNPSID (`usb: lease backend=Dwc2 … (mediated)` via `usb_dwc2` +
   HAL). EL0 `UsbHost::bind` / `user=usb` still blocked (see below). Host
   channels + BOT remain TODO.
5. **Noncoherent sync / IOMMU** — out of scope; QEMU virt is coherent identity.
6. **Default `just test` machine** — unchanged (`highmem-ecam` stays on unless
   USB scripts / `USB_XHCI=1` add `highmem-ecam=off`).

### Board cfg gap · `RTOS_BOARD=rpi-zero2w` + `Usb0` / `user=usb`

**Done (kernel):** shared [`kernel/src/usb_dwc2.rs`](../kernel/src/usb_dwc2.rs)
catalogue (`backend=Dwc2`, `mmio_live`, fixed `0x3f98_0000` / 64 KiB) +
mediated GSNPSID smoke on raspi3ap boot (`just test-zero2w`).

**Still missing for EL0 `usbd` / BOT:**

| Missing on Zero HAL | Where |
|---|---|
| Entire `primary` / `dynamic` / `el0` / `ram` / `space` not in Zero binary | `main.rs` (`cfg` qemu_virt\|rpi4 + `smp`) |
| `primary/dynamic/{driver,usb}.rs` (grant + SVC 132–139) | `primary/dynamic.rs` — usb stays qemu_virt |
| `shm::dma_owner` + aspace map for DMA pool | `primary/dynamic/shm.rs` |
| EL1 identity MMU + aspace | `hal/mod.rs` (`init_mmu_el1_identity` no-op) |
| SMP topology + `prepare_jobs` / ENABLE=1 for `user=usb` | `primary.rs` / `boot.rs` |
| FDT in `x0` + initrd → `/sbin/usbinit` | `usermode1.rs` (skipped on raspi3ap) |
| DWC2 host channels + BOT READ(10) | `userspace/usbd/dwc2.rs` |

Until those land, GSNPSID is readable from **EL1 mediated smoke**, not from
EL0 `usbd`. The DWC2 HC trait stub still runs without panic when bind fails on
`qemu_virt`.

Guest probes: `just test-usb-xhci-ops`, `just test-usb-bot`, `just test-zero2w`.
