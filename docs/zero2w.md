# Raspberry Pi Zero 2 W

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
runs `qemu-system-aarch64 -M raspi3ap -nographic -kernel …`. QEMU `raspi*` does
not pass an FDT in `x0` for bare `-kernel`; usermode-1 skips when FDT is absent.

Boot also peeks the onboard DWC2 core (GSNPSID + HPRT0) and prints
`usb: dwc2 GSNPSID=… HPRT0=…`. With `USB_ATTACH=1` (and optional `USB_HUB=1`)
the same script attaches `usb-storage` on `usb-bus.0` so HPRT0 ConnSts can show
`usb: dwc2 port connected`.

### `user=usb` / `Usb0` on this board

Not available yet. Driver SDK + USB lease modules, MMU/aspace, RAM allocator,
SMP dynamic, and FDT/initrd are qemu_virt (and partly rpi4) only — see
[`docs/usb-leases.md`](usb-leases.md) “Board cfg gap”. EL0 `usbd` DWC2 path stays
a stub until that catalogue can return `backend=Dwc2`.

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
