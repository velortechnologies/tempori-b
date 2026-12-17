# USB host · EL0 `usbd` scaffolding

This slice adds the shared **USB Host Controller API** and an EL0 daemon that
attempts the Driver SDK `Device::Usb0` lease, then falls back to a DWC2 HC stub
when bind fails. No live MMIO, IRQ, or enumeration yet.

## Layout

```
userspace/usb/          Host Controller API + class types (library)
  hc.rs                 port reset, EP0 control, bulk IN/OUT, completion
  bot.rs                CBW/CSW + SCSI READ(10); markers TEMPORI-USB-SECTOR*
  hub.rs                Hub descriptor / port status bits (no live traffic)
  vfs_names.rs          /bird/dev + /bird/sys path constants (see usb-vfs.md)
userspace/usbd/         EL0 binary that will own the controller
  main.rs               grant → UsbHost::bind; XhciPci vs Dwc2; stub fallback
  dwc2.rs               DWC2 HC trait stub (MMIO base 0x3f980000)
  xhci.rs               xHCI HC trait stub (rings/doorbell TODO)
```

Class drivers (`usb-storage`, …) sit above `usbd` later. For v1, Mass Storage
BOT may live inside `usbd` until IPC/SHM is ready. QEMU profiles and the smoke
disk image stay in [`docs/usb.md`](usb.md). Lease ops:
[`docs/usb-leases.md`](usb-leases.md).

## Grant and bind

`Device::Usb0` exists. A supervisor grants before resume:

```text
tempori::driver::grant(usbd_pid, Device::Usb0)?;
```

`usbd` then:

```text
let pool = shm::create(USB_POOL_PAGES)?;
let host = UsbHost::bind(pool)?; // backend = XhciPci | Dwc2
```

- **XhciPci** — qemu-virt / Pi 4 path: pool + identity `bus_addr` work; mediated
  MMIO returns device error until PCI BAR0 / MSI land. `usbd` runs the local
  `Xhci` HC stub (`port_reset` / transfers → denied) until rings exist.
- **Dwc2** — Zero / `raspi3ap` catalogue: fixed core window; host channels not
  programmed yet; local `Dwc2` HC stub.
- **No grant** — `bind` returns 8; `usbd` keeps the local `Dwc2` HC stub
  (`port_reset` / transfers → denied).

VFS path sketch (not registered in vfsd yet): [`docs/usb-vfs.md`](usb-vfs.md).

`usbd` builds and packs into RAMFS when launched with `./run … user=usb`.

## Remaining gaps (block guest BOT READ)

1. **Live MMIO** — PCI BAR mediation for qemu-xhci, or DWC2 fixed-window
   programming on Zero / `raspi3ap`.
2. **IRQ** — MSI → GIC (xHCI) or OTG SPI (DWC2); `UsbHost::wait` stays quiet.
3. **DWC2 host channels** — HPRT0, channel FIFO, bulk/control completion in
   `userspace/usbd/dwc2.rs`.
4. **xHCI rings** — TRB/event ring + doorbell once BAR is live (EL0 on the
   pinned pool).

Until those land, a guest BOT `READ(10)` of LBA 0 cannot match
`TEMPORI-USB-SECTOR0`.

## Build / pack

Host unit tests (BOT layout + sector marker):

```sh
cargo test -p tempori --manifest-path userspace/Cargo.toml
```

Cross-compile the library and `usbd` the same way as other EL0 apps (also
done by `./run` when `user=usb` is present):

```sh
tmp=$(mktemp -d)
rustc --edition 2024 --target aarch64-unknown-none-softfloat \
  --crate-name tempori --crate-type rlib -C panic=abort -C opt-level=z \
  -C embed-bitcode=yes userspace/lib.rs -o "$tmp/libtempori.rlib"
rustc --edition 2024 --target aarch64-unknown-none-softfloat \
  -C panic=abort -C opt-level=z -C lto=fat \
  -C link-arg=-Tuserspace/init/init.ld -C link-arg=-zmax-page-size=4096 \
  --extern tempori=$tmp/libtempori.rlib \
  userspace/usbd/main.rs -o "$tmp/usbd"
```

Interactive / initrd packaging: `./run user=usb` (or combine with other
`user=` modes). `scripts/usermode1_common.py` includes `sbin/usbd` when the
binary exists in the bindir.

Aggregate host topology smoke: `just test-usb` (optional Zero HAL:
`USB_TEST_ZERO2W=1`).

## Next

1. Wire live MMIO + IRQ for the selected backend.
2. Implement DWC2 host channels on `raspi3ap` against `target/usb-smoke.img`.
3. BOT `READ(10)` of LBA 0 → match `TEMPORI-USB-SECTOR0` byte-for-byte.
4. xHCI ring path on qemu-virt once BAR/MSI are mediated.
