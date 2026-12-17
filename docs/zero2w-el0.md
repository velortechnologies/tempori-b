# Zero 2 W · smallest EL0 + initrd path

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
  └── primary      NOT enabled (still needs feature = "smp" + qemu_virt|rpi4)

hal/rpi_zero2w
  ├── uart, gic (BCM2836 shim), usb (EL1 DWC2 smoke)
  ├── mmu  → path qemu_virt/mmu.rs  (unified GiB-0 L2 + LOCAL @ 0x4000_0000)
  └── aspace → path qemu_virt/aspace.rs

hal/mod.rs
  └── init_mmu_el1_identity / sched_resolved_ttbr0 include rpi_zero2w

boot (primary/boot.rs)
  ├── ram::init_fixed(GUEST_RAM_BYTES)   // no FDT
  ├── usermode1 fixed initrd @ ZERO_INITRD_LOAD
  └── el0::run(/sbin/init) when initrd present

Not in this slice (Usb0 / usbd blockers):
  ├── primary + feature = "smp" + prepare_jobs / dynamic
  ├── primary/dynamic/{driver,usb,shm}.rs for rpi_zero2w
  ├── Driver SDK ENABLE=1 + userspace usbinit/usbd
  └── DWC2 host channels + BOT READ(10)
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
`-device loader` for initrd bytes). There is still **no** `/chosen` bootargs,
so when a fixed initrd is present the kernel always runs `/sbin/init`.

## Recipes

```sh
just test-zero2w       # HAL only (no initrd loader) — must keep passing
just test-zero2w-el0   # build zero-el0 userspace + initrd + require hello
just test-usb-bot      # qemu_virt xHCI BOT — must stay green
```

Userspace binary: `userspace/zero-el0/main.rs` (SVC write + exit).
Script: `scripts/qemu-zero2w-el0.py`.

## Serial success markers (`test-zero2w-el0`)

1. `temporis stage0: boot OK` / `Board: rpi-zero2w` / `CurrentEL=1`
2. `mmu-a: EL1 stage-1 MMU on (identity PA==VA)`
3. `usermode-1: fixed initrd at ZERO_INITRD_LOAD`
4. `[usermode-1] /sbin/init: located, valid ELF`
5. `zero-el0: hello`
6. `el0: init exit 0`
7. `0: ready`

## Usb0 / usbd blockers (honest)

EL0 hello does **not** grant `Device::Usb0`. Still missing for guest BOT on Zero:

1. Compile `primary` / `dynamic` for `rpi_zero2w` (today: `qemu_virt|rpi4` + `smp`).
2. Wire `primary/dynamic/usb.rs` to the shared `usb_dwc2` catalogue (already EL1-proven).
3. SHM DMA pool + aspace map for the lease.
4. Pack `usbinit` / `usbd` into the initrd and a supervisor path (`user=usb`).
5. DWC2 host-channel + BOT READ(10) in `userspace/usbd` (xHCI path is virt-only today).

EL1 lease smoke remains: `just test-zero2w` → `usb: lease backend=Dwc2` + mediated GSNPSID.
