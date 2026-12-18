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
| `raspi3ap` has **no** `dumpdtb` / no FDT in `x0` for bare `-kernel` | No virt-style `linux,initrd-*` merge; use a **fixed PA loader** |
| Low peripherals at `0x3f00_0000` share **VA GiB 0** with RAM | Identity MMU needs a **unified L2** (not separate GIC/RAM GiB slots) |
| Guest RAM is **512 MiB** from PA 0 | `phys::BASE = 0`; do **not** map virt PCI windows into RAM |
| Thin HAL historically omitted `el0` / `ram` / `space` | Those modules are now cfg-enabled for this board |

## Cfg / module graph

`build.rs` sets `cfg(board = "rpi_zero2w")` from `RTOS_BOARD=rpi-zero2w`.

```text
main.rs
  ├── el0          cfg(qemu_virt | rpi4 | rpi_zero2w)
  ├── ram          cfg(qemu_virt | rpi4 | rpi_zero2w)
  ├── space        cfg(qemu_virt | rpi4 | rpi_zero2w)
  ├── asm.rs       el0.s for the same boards
  └── primary      cfg(feature = "smp") + qemu_virt|rpi4|rpi_zero2w

hal/rpi_zero2w
  ├── uart, gic (BCM2836 shim + mailbox-0 IPI), usb (EL1 DWC2 smoke)
  ├── mmu  → path qemu_virt/mmu.rs  (unified GiB-0 L2 + LOCAL @ 0x4000_0000)
  └── aspace → path qemu_virt/aspace.rs

hal/mod.rs
  └── init_mmu_el1_identity / sched_resolved_ttbr0 include rpi_zero2w

boot (primary/boot.rs)
  ├── ram::init_fixed(GUEST_RAM_BYTES)   // no FDT
  ├── usermode1 fixed initrd @ ZERO_INITRD_LOAD
  ├── el0::run(/sbin/init) when initrd has no usbinit
  └── if /sbin/usbinit present + --features smp → synthetic smp=2 user=usb

Usb0 / usbd (this slice, --features smp + packed usbinit/usbd):
  ├── primary/dynamic/{driver,usb,shm} for rpi_zero2w
  ├── UsbHost::bind → backend=Dwc2 + mediated GSNPSID
  └── DWC2 host channels + BOT READ(10) → `just test-zero2w-usb-bot`
```

## Fixed initrd contract

| Item | Value |
|---|---|
| Load PA | `ZERO_INITRD_LOAD` = `0x1f00_0000` |
| Max size | `ZERO_INITRD_MAX` = 1 MiB |
| Format | `u64` LE length + uncompressed ustar with `/sbin/init` |
| Host packing | `-device loader,file=…,addr=0x1f000000,force-raw=on` |
| Guest detect | length prefix; `ustar` magic at tar offset 257 |

QEMU `raspi3ap` accepts the generic loader device (same idea as virt’s
`-device loader` for initrd bytes). There is still **no** `/chosen` bootargs:
hello path runs `/sbin/init`; if `/sbin/usbinit` is packed and the kernel is
built with `--features smp`, boot synthesizes `smp=2 user=usb`.

## Recipes

```sh
just test-zero2w          # HAL only (no initrd loader) — must keep passing
just test-zero2w-el0      # build zero-el0 userspace + initrd + require hello
just test-zero2w-usb-el0  # smp + usbinit/usbd → Dwc2 bind + GSNPSID (+ usb-storage)
just test-zero2w-usb-bot  # same + DWC2 channels → usbd: bot sector0 OK
just test-usb-bot         # qemu_virt xHCI BOT — must stay green
```

Userspace binary: `userspace/zero-el0/main.rs` (SVC write + exit).
Script: `scripts/qemu-zero2w-el0.py`. USB EL0: `scripts/qemu-zero2w-usb-el0.py`.
BOT: `scripts/qemu-zero2w-usb-bot.py`.

## Serial success markers (`test-zero2w-el0`)

1. `temporis stage0: boot OK` / `Board: rpi-zero2w` / `CurrentEL=1`
2. `mmu-a: EL1 stage-1 MMU on (identity PA==VA)`
3. `usermode-1: fixed initrd at ZERO_INITRD_LOAD`
4. `[usermode-1] /sbin/init: located, valid ELF`
5. `zero-el0: hello`
6. `el0: init exit 0`
7. `0: ready`

## Usb0 / usbd status (honest)

**Done:** `just test-zero2w-usb-el0` → `usbd: UsbHost bound backend=Dwc2` +
`usbd: Dwc2 GSNPSID mediated OK` (kernel `--features smp`, fixed initrd with
`usbinit`/`usbd`, synthetic `smp=2 user=usb`, `usb-storage` on `usb-bus.0`).

**BOT:** `just test-zero2w-usb-bot` → same bind path plus DWC2 host channels
(port reset, control, bulk) and BOT READ(10) LBA0 → `usbd: bot sector0 OK`.
Completions are polled (`HCINT`); BCM2836 USB IRQ is not yet wired to EL0
`UsbHost::wait`. xHCI BOT remains virt-only via `just test-usb-bot`.

EL1 lease smoke remains: `just test-zero2w` → `usb: lease backend=Dwc2` + mediated GSNPSID.
