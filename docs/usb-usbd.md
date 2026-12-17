# USB host · EL0 `usbd` scaffolding (DWC2)

This slice adds the shared **USB Host Controller API** and a stub EL0 daemon
for the Zero / QEMU `raspi3ap` DWC2 path. No live MMIO or enumeration yet.

## Layout

```
userspace/usb/          Host Controller API + BOT/SCSI types (library)
  hc.rs                 port reset, EP0 control, bulk IN/OUT, completion
  bot.rs                CBW/CSW + SCSI READ(10); markers TEMPORI-USB-SECTOR*
userspace/usbd/         EL0 binary that will own the controller
  main.rs               stub banner + BOT self-check
  dwc2.rs               DWC2 backend stub (MMIO base 0x3f980000)
```

Class drivers (`usb-storage`, …) sit above `usbd` later. For v1, Mass Storage
BOT may live inside `usbd` until IPC/SHM is ready. QEMU profiles and the smoke
disk image stay in [`docs/usb.md`](usb.md).

## Missing Driver SDK grant

`tempori::driver::Device` today is only `Uart1`, `FwCfg`, and `Virtio0`. There
is no DWC2 (or generic MMIO) grant for BCM283x USB at `0x3f980000`, and no IRQ
binding for the OTG controller.

Until the kernel assigns an exclusive lease to the `usbd` process:

- `usbd` builds and packs into RAMFS when launched with `./run … user=usb`
- `Dwc2` implements [`HostController`] but returns error `8` (denied) for
  port reset / transfers
- Real channel programming (HPRT0, host channels, FIFO) remains TODO in
  `userspace/usbd/dwc2.rs`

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

## Next (out of this slice)

1. Kernel Driver SDK: grant DWC2 MMIO window + IRQ to one EL0 process.
2. Implement DWC2 host channels on `raspi3ap` against `target/usb-smoke.img`.
3. BOT `READ(10)` of LBA 0 → match `TEMPORI-USB-SECTOR0` byte-for-byte.
4. Optional xHCI backend behind the same HC API for Pi 4 / `qemu-xhci`.
