# Raspberry Pi Zero 2 W

**BROKEN / incomplete board support.** The raspi3ap DWC2 smoke test is an
emulation fixture. Generic bpoll IRQ descriptors are unavailable on this
target. Board validation and IRQ integration are outstanding.

Physical board: RP3A0 (BCM2710A1), 4× Cortex-A53, 512 MiB RAM, DWC2 OTG on the
data micro-USB (host needs an OTG adapter). There is **no GIC**; IRQs use the
BCM283x local controller (`bcm2836-control` @ `0x40000000`) plus ARMCTRL
(`bcm2835-ic`).

## HAL (`RTOS_BOARD=rpi-zero2w`)

Board module: `kernel/src/hal/rpi_zero2w/` (same shape as `rpi4` / `rpi5`:
constants + `uart` + interrupt shim named `gic` for existing `bsp::gic::*`
call sites).

| Item | Value |
|---|---|
| Link / load | `0x80000` (`linker-rpi5.ld`) |
| UART | PL011 @ `0x3f201000`, 48 MHz → IBRD/FBRD 26/3 |
| Timer IRQ | BCM2836 `CORE0_TIMER_IRQCNTL` bit1 (`CNTPNSIRQ`) |
| Synthetic IAR | `PPI_ARCH_TIMER` (30) when local source bit1 is set |

Build + QEMU (`raspi3ap` is the stand-in machine; QEMU has no `zero2w` name):

```sh
just test-zero2w          # non-interactive: boot OK + Board + CurrentEL=1
just boot-zero2w          # interactive serial
```

Equivalent:

```sh
RTOS_BOARD=rpi-zero2w cargo build -p kernel --target aarch64-unknown-none-softfloat
python3 scripts/qemu-zero2w-boot.py probe
```

`scripts/qemu-zero2w-boot.py` objcopies the ELF to `target/zero2w-kernel.img` and
runs `qemu-system-aarch64 -M raspi3ap -nographic -kernel …`. The script also passes a checked-in
minimal DTS (`scripts/dts/zero2w-qemu.dts`, compiled by `dtc`) with `-dtb`, the initrd
with `-initrd` and the boot arguments with `-append`. QEMU `raspi3ap` then hands the DTB
to the kernel in `x0`. This is the same `/chosen` contract as `virt`.

Boot also peeks the onboard DWC2 core (GSNPSID + HPRT0) and prints
`usb: dwc2 GSNPSID=… HPRT0=…`, then runs the lease catalogue smoke
(`usb: lease backend=Dwc2 window=0x3f980000 …` via `kernel/src/usb_dwc2.rs`). With
`USB_ATTACH=1` (and optional `USB_HUB=1`) the same script attaches `usb-storage`
on `usb-bus.0` so HPRT0 ConnSts can show `usb: dwc2 port connected`.

### `user=usb` / `Usb0` on this board

**EL0 hello / initrd:** `el0` / `ram` / `space` + unified GiB-0 MMU are compiled
for this board. The kernel reads RAM, the initrd and the boot arguments from the
DTB. See [`docs/zero2w-el0.md`](zero2w-el0.md) (`just test-zero2w-el0` →
`zero-el0: hello`).

**EL0 `usbinit` / `usbd` / `Usb0`:** `just test-zero2w-usb-bot` runs the DWC2
host channels, reads and writes `/bird/dev/sda` through `blkread` and compares the disk image.
The DWC2 IRQ is ARMCTRL GPU IRQ 9, routed to the `usbd` core. See
[`docs/usb-leases.md`](usb-leases.md). The Zero initrd has no shell, so the shell
checks run on `virt` only (`just test-usb-vfs`).

## QEMU USB topology (DWC2)

| Item | Value |
|---|---|
| Machine | `raspi3ap` |
| USB HC | onboard `dwc2-usb` on `usb-bus.0` |
| RAM | **must** be 512 MiB |

```sh
just usb-image
just test-usb-qemu
USB_HUB=1 just test-usb-qemu
just qemu-zero2w-usb
```

Sector markers: `TEMPORI-USB-SECTOR0` / `SECTOR1` in `scripts/qemu_usb.py`.
Device argv helper: `zero2w_usb_device_args` in `scripts/qemu_usb.py`.

Manual:

```sh
IMG=target/usb-smoke.img
qemu-system-aarch64 -M raspi3ap -nographic -serial null -monitor stdio -S \
  -drive if=none,id=usbstick,format=raw,file=$IMG,readonly=on \
  -device usb-storage,bus=usb-bus.0,port=1,drive=usbstick,id=usbmsd0
```

See also `docs/usb.md`.
