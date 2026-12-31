# Raspberry Pi Zero 2 W

**BROKEN on hardware: no boot on a physical board is verified.** All checks run on
QEMU `raspi3ap`. There, four cores, device interrupts, the shell, USB and I2C1 work.
See [Limits](#limits) for the open board work.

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
| Core mail | BCM2836 mailbox 0, reported as INTID 1 |
| Device IRQ | GPU IRQ `n` of the ARMCTRL, reported as INTID `64 + n` |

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
See [`docs/usb-leases.md`](usb-leases.md). `just test-usb-vfs` runs the shell checks on this
board too.

## Userspace on four cores

```sh
./run-bird --zero2w                               # shell on four cores
./run-bird --zero2w smp=4 isolated=2 dedicated=3 user=bsh
USB_ATTACH=1 ./run-bird --zero2w smp=4 user=usb   # shell with /bird/dev/sda
```

The boot arguments are the same as on `virt`. The board has cores 0 to 3, so `smp` is 1 to 4.
Profiles that need VirtIO or the second PL011 of `virt` stop with a message.

```sh
just test-zero2w-smp     # shell, SMP, dynamic, memory and bare smokes of virt on this board
just test-zero2w-i2c     # I2C1 lease, interrupt line and driver
just test-usb-vfs        # USB through the shell, on virt and on this board
```

`run-bird` and each smoke script take the board from `TEMPORI_BOARD=zero2w`. `--zero2w` sets it for
one command. `scripts/board.py` holds the facts that differ between the boards.

## Device interrupts

The ARMCTRL has 64 GPU interrupt lines in two banks. `bsp::gic::spi` masks and unmasks one line.
Boot masks all lines, the ARM-side sources and the FIQ, because the firmware can leave some enabled.

One BCM2836 register steers all GPU lines to one core. The kernel sets it to core 1 at boot and
never changes it. The handler masks the line, records the event and sends mail to the core of the
owner. Thus two drivers on different cores can own two lines. Isolated, dedicated and bare cores
get no device interrupts.

| Device | GPU IRQ | INTID | Lease | bpoll line |
|---|---|---|---|---|
| DWC2 | 9 | 73 | `Usb0` | 6 |
| BSC1 (I2C1) | 53 | 117 | header `I2c1` | 4 |

## I2C1

`drivers=header` enables the header lease. This board mediates `I2c1` only: a grant of GPIO,
network or Wi-Fi returns error 3. The driver is the `i2cd` of the Pi 4, without changes.

The test bus holds an EEPROM at `0x6a`. QEMU has no pull-ups on GPIO 2 and 3, so the test sets
both levels before the cores start. The test runs combined register reads and a missing device.
QEMU cannot run the plain write and plain read of `i2cd`: its FIFO accepts data only during a
transfer.

## Limits

- No test ran on a physical board.
- No test holds the DWC2 and the I2C1 line at the same time.
- No cache maintenance for DMA. QEMU is coherent.
- The I2C clock divider is the one of the Pi 4. Check the core clock on the board.
- GPIO, its pulls and edges, the network and Wi-Fi are absent.
- USB storage behind a hub needs DWC2 split transactions.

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
