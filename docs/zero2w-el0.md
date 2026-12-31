# Zero 2 W · smallest EL0 + initrd path

**BROKEN / incomplete board support.** The raspi3ap DWC2 smoke test is an
emulation fixture. Generic bpoll IRQ descriptors are unavailable on this
target. Board validation and IRQ integration are outstanding.

Goal: run a tiny EL0 `_start` on `RTOS_BOARD=rpi-zero2w` under QEMU
`raspi3ap` that prints `zero-el0: hello` on UART. This is the gate before
`user=usb` / `Usb0` / DWC2 guest BOT on Zero.

## Why this board is special

| Fact | Consequence |
|---|---|
| `raspi3ap` passes a DTB in `x0` for a raw `-kernel` image only when `-dtb` is given | The harness passes a checked-in minimal DTS, compiled by `dtc` |
| Low peripherals at `0x3f00_0000` share **VA GiB 0** with RAM | Identity MMU needs a **unified L2** (not separate GIC/RAM GiB slots) |
| Guest RAM is **512 MiB** from PA 0 | `phys::BASE = 0`; the kernel reads RAM from `/memory` in the DTB |
| The DTB sits at `0x0820_0000`, above the 16 MiB early map | The kernel maps the DTB blocks early (`mmu::map_boot_blob`) |
| Peripherals see RAM through a GPU bus alias (`0xC000_0000`) | `dma-ranges` in the DTS gives the window. See [`usb-leases.md`](usb-leases.md) |

## Cfg / module graph

`build.rs` sets `cfg(board = "rpi_zero2w")` from `RTOS_BOARD=rpi-zero2w`.

```text
main.rs
  ├── el0, ram, space   cfg(qemu_virt | rpi4 | rpi_zero2w)
  ├── asm.rs            el0.s for the same boards
  └── primary           cfg(feature = "smp") + qemu_virt|rpi4|rpi_zero2w

hal/rpi_zero2w
  ├── uart, gic (BCM2836 shim + mailbox-0 IPI), usb (EL1 DWC2 smoke)
  ├── mmu  → path qemu_virt/mmu.rs  (unified GiB-0 L2 + LOCAL @ 0x4000_0000)
  └── aspace → path qemu_virt/aspace.rs

boot (primary/boot.rs)
  ├── map the DTB early, ram::init from /memory
  ├── usermode1: initrd from /chosen linux,initrd-start/end (plain ustar)
  ├── user= tokens from /chosen bootargs
  └── el0::run(/sbin/init) or the user=usb profile

Usb0 / usbd (--features smp + packed usbinit/usbd/blkread):
  ├── primary/dynamic/{driver,usb,shm} for rpi_zero2w
  ├── UsbHost::bind → backend=Dwc2, bus address from dma-ranges
  └── DWC2 host channels + BOT READ(10) → `just test-zero2w-usb-bot`
```

## Boot contract

| Item | Value |
|---|---|
| DTB | `scripts/dts/zero2w-qemu.dts`, compiled to a temporary `.dtb`, QEMU `-dtb` |
| Initrd | plain ustar, QEMU `-initrd`; the DTB `/chosen` holds its range |
| Boot arguments | QEMU `-append` becomes `/chosen/bootargs` |
| Helpers | `scripts/qemu_zero2w.py` (`zero2w_qemu_argv`, `run_serial`, `check_serial`) |

Real Zero 2 W firmware passes a DTB in `x0` the same way. The serial log must
never show a fixed initrd address. `check_serial` fails on such a line.

## Recipes

```sh
just test-zero2w          # HAL only (no initrd) — must keep passing
just test-zero2w-el0      # build zero-el0 userspace + initrd + require hello
just test-zero2w-usb-el0  # smp + usbinit/usbd → Dwc2 bind + regs mapped (+ usb-storage)
just test-zero2w-usb-bot  # same + DWC2 channels → blkread: /bird/dev/sda lba0 OK
just test-usb-bot         # qemu_virt xHCI BOT — must stay green
```

Userspace binary: `userspace/zero-el0/main.rs` (SVC write + exit).
Script: `scripts/qemu-zero2w-el0.py`. USB EL0: `scripts/qemu-zero2w-usb-el0.py`.
BOT: `scripts/qemu-zero2w-usb-bot.py`.

## Serial success markers (`test-zero2w-el0`)

1. `temporis stage0: boot OK` / `Board: rpi-zero2w` / `CurrentEL=1`
2. `mmu-a: EL1 stage-1 MMU on (identity PA==VA)`
3. `usermode-1` finds the initrd range in `/chosen`
4. `[usermode-1] /sbin/init: located, valid ELF`
5. `zero-el0: hello`
6. `el0: init exit 0`
7. `0: ready`

## Usb0 / usbd status

`just test-zero2w-usb-el0` → `usbd: UsbHost bound backend=Dwc2` and
`usbd: regs mapped` (kernel `--features smp`, initrd with `usbinit`/`usbd`,
`user=usb` from `-append`, `usb-storage` on `usb-bus.0`).

`just test-zero2w-usb-bot` adds the DWC2 host channels (port reset, control,
bulk), the Bulk-Only probe and `/bird/dev/sda`. The peer `blkread` reads and
writes blocks (see [`usb-vfs.md`](usb-vfs.md)). The script boots with a read-only and
with a writable medium and compares the disk image. Completions wait for the DWC2 IRQ
(ARMCTRL GPU IRQ 9, routed to the `usbd` core).

Limits: the initrd has no shell, so the shell checks run on `virt`. BOT behind
a hub needs DWC2 split transactions and is out of scope.
