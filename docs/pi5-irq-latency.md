# Raspberry Pi 5 IRQ latency evidence

This document is the analysis ledger for `mode=test-irq-latency` on Raspberry Pi 5.
Brief summaries and raw serial evidence also belong in Tabularium meeting
`rtos/meetings/rt-3a-latency`.

## Control decision

RT-3a is a measurement task first. Do not tune the IRQ, logging, or scheduler
paths until the Pi 5 evidence is captured and reviewed.

Required evidence per run:

- kernel git hash and build profile
- Raspberry Pi firmware / boot notes from `pi5-full-rite[scroll-evidence]`
- `cmdline.txt` mode proving `mode=test-irq-latency`
- counter frequency and timer path lines from serial
- IRQ/FIQ routing line from the harness
- raw serial block through `irq-latency: VERDICT=COMPLETE`
- parsed `delivery_ticks` and `wake_to_thread_ticks` min / mean / p99 / max

## Current harness constraints

- Pi 5 sample cap is 512 samples per boot.
- QEMU sample cap is 64 samples per boot.
- The Pi 5 `mode=test-irq-latency` path omits idle `svc #26, x8=2` polling, so samples
  should come from the timer PPI path.
- The harness records `CNTP_CVAL_EL0`, `CNTPCT_EL0` at IRQ entry, IRQ exit, and
  thread resume. It prints after completion; there is no per-sample UART in the
  IRQ path.
- The current condition is an idle-timer measurement: one sleeping measurer plus
  the timer/scheduler path, not a loaded scheduler stress profile.

## QEMU reference bundle (not Pi)

For **comparison / CI** only: three successive QEMU `virt` captures live in
**`docs/rt3a-irq-latency-qemu-reference-runs.md`** (regenerate with
`just collect-rt3a-qemu-reference`). Same meeting scroll may hold a copy for the
Inquisition — **do not** treat `Board: qemu-virt` as RT-3a silicon proof.

| QEMU ref run | samples | delivery p99 (ticks) | wake_to_thread p99 (ticks) |
| --- | --- | --- | --- |
| 1 | 64 | 1500 | 812 |
| 2 | 64 | 1625 | 687 |
| 3 | 64 | 1749 | 500 |

## Acceptance policy

Default RT-3a evidence is 512 samples x 3 release-mode Pi 5 runs unless the
Enginseer orders a separate code patch to raise `SAMPLE_CAP`.

The conclusion must use one of these states:

- pass against a predeclared worst-case budget
- fail against a predeclared worst-case budget
- no hard-realtime claim because no budget was declared before measurement

## Lab commands (Omnissiah’s rite)

Single flash + serial gate (destructive on management host `PI5_BOOT_PART`, default `/dev/sda1`):

```bash
export PI5_HOST=root@…
export PI5_I_WILL_FLASH_SDA=1   # or PI5_AUTOMATED_RITE=1 in trusted CI
export PI5_REMOTE_OBJCOPY=1     # when local objcopy is missing
just flash test-irq-latency
```

Triple capture (three boots, **release** kernel each time) — appends fenced raw serial **below**,
writes **`artifacts/rt3a-tabularium-mirror.md`** (gitignored) for a one-shot paste into Tabularium
`rtos/meetings/rt-3a-latency`, and prints a reminder on stderr:

```bash
just pi5-irq-latency-evidence
```

Serial-only check after cmdline already contains `mode=test-irq-latency`:

```bash
export PI5_HOST=root@…
just test-pi5-irq-latency
```

## Parsed summary (Pi 5 lab, 2026-04-23)

| Run | samples | delivery ticks min/mean/p99/max | wake_to_thread ticks min/mean/p99/max | notes |
| --- | --- | --- | --- | --- |
| 1 | 512 | 116 / 124 / 147 / 161 | 625 / 637 / 650 / 654 | idle-timer; `kernel8.img` SHA256 `664ad758…` |
| 2 | 512 | 116 / 124 / 151 / 163 | 625 / 637 / 650 / 653 | same image / cmdline |
| 3 | 512 | 115 / 124 / 154 / 160 | 625 / 637 / 651 / 654 | same image / cmdline |

Full triple bundle (scroll-evidence + UART): **`docs/rt3a-pi5-irq-latency-evidence-runs.md`**.

**Conclusion state:** **no hard-RT claim (budget undeclared)** — meeting `rt-3a-latency` still requires Enginseer ink or void before pass/fail.

## Run log

Captures from `just pi5-irq-latency-evidence` or manual `just flash test-irq-latency` runs are appended
below. Each block should reach `irq-latency: VERDICT=COMPLETE`.
### Pi 5 run 1/3 — 2026-04-23T00:41:55Z (UTC)

- kernel tree HEAD: `fe946cb5108d5e2779b97236b3dd13b31361b434`
- idle-timer condition, up to 512 samples; budget per meeting rt-3a-latency

```text
pi5-full-rite: PI5_HOST=root@10.90.1.120 BOOT_PART=/dev/sda1 SERIAL=/dev/ttyUSB0
pi5-full-rite[remote]: BOOT_DEV=/dev/sda1 REMOTE_IMG=/tmp/temporis_kernel.img MIRROR_PI5=1 PI5_FORCE_KERNEL8=0 PI5_CMDLINE_MODE_VAL_len=16 strip_mode=0 minimal_bm=1
{"jsonrpc":"","id":"1","result":{"err":null,"exitcode":0,"finished":true,"node":"cmod4","oid":"unit:lab/rl/2/2","out":null,"params":{"value":0},"priority":100,"status":"completed","svc":"eva.controller.modbus.rl2","time":{"accepted":1776904917.8248506,"completed":1776904917.8809636,"created":1776904917.8242106,"pending":1776904917.8249712,"running":1776904917.8249767},"uuid":"49a4b94a-2e12-4f4b-8aca-066da6d0b65c"}}
Devboard is OFF, card connected to the host at /dev/sda
pi5-full-rite[remote]: sha256(staged)=664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1 expect=664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
NAME  SIZE FSTYPE LABEL
sda1  512M vfat   bootfs
NAME        MAJ:MIN RM  SIZE RO TYPE MOUNTPOINTS
sda           8:0    1   58G  0 disk 
├─sda1        8:1    1  512M  0 part 
└─sda2        8:2    1  2.1G  0 part 
mmcblk0     179:0    0 29.8G  0 disk 
├─mmcblk0p1 179:1    0  512M  0 part /boot/firmware
└─mmcblk0p2 179:2    0 29.3G  0 part /
pi5-full-rite[remote]: FSTYPE(/dev/sda1)=vfat
pi5-full-rite[remote]: config.txt (enable_uart / arm_64bit / kernel hints):
arm_64bit=1
enable_uart=1
arm_64bit=1
kernel=kernel8.img
pi5-full-rite[remote]: cmdline.txt minimal bare-metal (console=serial0,115200 mode=…)
console=serial0,115200 mode=test-irq-latency 
pi5-full-rite[remote]: slot from config.txt kernel= → kernel8.img
pi5-full-rite[remote]: kernel images on boot partition (pre-flash):
-rwxr-xr-x 1 root root 49152 Apr 23 01:38 /mnt/temporis_pi5_rite/kernel_2712.img
-rwxr-xr-x 1 root root 49152 Apr 23 01:38 /mnt/temporis_pi5_rite/kernel8.img
pi5-full-rite[remote]: target file: /mnt/temporis_pi5_rite/kernel8.img
pi5-full-rite[remote]: WARNING: firmware loads kernel8.img via config — kernel_2712.img on FAT may be stale
pi5-full-rite[remote]: mirroring image to kernel_2712.img and kernel8.img
-rwxr-xr-x 1 root root 49152 Apr 23 01:42 /mnt/temporis_pi5_rite/kernel8.img
pi5-full-rite[remote]: sha256(on FAT) kernel8.img=664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
pi5-full-rite[remote]: sha256(on FAT) kernel_2712.img=664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
pi5-full-rite[remote]: sha256(on FAT) kernel8.img=664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
pi5-full-rite[scroll-evidence]: paste with serial capture into Tabularium (pi-2 / ipc-pi5)
pi5-full-rite[scroll-evidence]: KERNEL_ON_FAT=kernel8.img
pi5-full-rite[scroll-evidence]: CONFIG_KERNEL_BASENAME=kernel8.img
pi5-full-rite[scroll-evidence]: MIRROR_STANDARD_KERNELS=1
pi5-full-rite[scroll-evidence]: SHA256_PRIMARY_ON_FAT=664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
pi5-full-rite[scroll-evidence]: ls_kernel_star_img:
-rwxr-xr-x 1 root root 49152 Apr 23 01:42 /mnt/temporis_pi5_rite/kernel_2712.img
-rwxr-xr-x 1 root root 49152 Apr 23 01:42 /mnt/temporis_pi5_rite/kernel8.img
pi5-full-rite[scroll-evidence]: sha256_each_kernel_img:
pi5-full-rite[scroll-evidence]:   kernel_2712.img 664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
pi5-full-rite[scroll-evidence]:   kernel8.img 664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
pi5-full-rite[scroll-evidence]: config.txt (enable_uart / arm_64bit / kernel):
arm_64bit=1
enable_uart=1
arm_64bit=1
kernel=kernel8.img
pi5-full-rite[scroll-evidence]: cmdline.txt (FAT → firmware bootargs; first 400 bytes):
console=serial0,115200 mode=test-irq-latency

pi5-full-rite[scroll-evidence]: compare sha256_each_kernel_img — mismatched sibling + WARNING above means two different kernels on FAT (meeting pi-2 / Ferrum)
{"jsonrpc":"","id":"1","result":{"err":null,"exitcode":0,"finished":true,"node":"cmod4","oid":"unit:lab/rl/2/2","out":null,"params":{"value":1},"priority":100,"status":"completed","svc":"eva.controller.modbus.rl2","time":{"accepted":1776904923.6074562,"completed":1776904923.661938,"created":1776904923.6068141,"pending":1776904923.6076045,"running":1776904923.6076102},"uuid":"c0f211d1-0779-419e-bda8-d132c672ea9e"}}
Devboard is ON
pi5-full-rite[remote]: devboard on — serial capture follows (stage0 banner is one-shot)
pi5-full-rite[remote]: PI5_DEVBOARD_RESET cold cycle before serial capture
RP1_UART 0000001c00030000
  4.80 MESS:00:00:04.801486:0: board: boardrev c04171 otp c04171
  4.07 Read /config.txt bytes     1403 hnd 0xab51
  4.81 MESS:00:00:04.814403:0: Initial voltage 800000 temp 40577
  5.01 MESS:00:00:05.014870:0: avs_2712: AVS pred 8664 866400 temp 40028
  5.01 MESS:00:00:05.018469:0: vpred 866 mV +0
  5.02 MESS:00:00:05.022681:0: over-voltage idle: 0 avs: 106400 delta: 0 (0x00000000)
  5.65 MESS:00:00:05.654328:0: FB framebuffer_swap 1
  5.67 MESS:00:00:05.674085:0: Select resolution HDMI0/2 hotplug 0 max_mode 2
  5.67 MESS:00:00:05.678152:0: Select resolution HDMI1/2 hotplug 0 max_mode 2
  5.69 Loading 'initramfs8' to 0x00000000 offset 0x0
  6.83 Read initramfs8 bytes 11569550 hnd 0x8e1b
  6.24 MESS:00:00:06.242138:0: initramfs (initramfs8) loaded to 0x2e4f7000 (size 0xb0898e)
  6.24 MESS:00:00:06.247372:0: dtb_file 'bcm2712-rpi-5-b.dtb'
  6.25 Loading 'bcm2712-rpi-5-b.dtb' to 0x00000000 offset 0x100
  6.66 Read bcm2712-rpi-5-b.dtb bytes    80218 hnd 0xeb
  6.09 Read /overlays/overlay_map.dtb bytes     5255 hnd 0x772a
  6.18 Read /overlays/bcm2712d0.dtbo bytes     1491 hnd 0x7619
  6.34 MESS:00:00:06.343550:0: Loaded overlay 'bcm2712d0'
  6.41 PCIEx1: PWR 0 DET_WAKE 0
  6.30 Read /config.txt bytes     1403 hnd 0xab51
  6.43 MESS:00:00:06.432124:0: dtparam: i2c_arm=on
  6.44 MESS:00:00:06.448475:0: dtparam: i2s=on
  6.45 MESS:00:00:06.454228:0: Unknown dtparam 'i2s' - ignored
  6.45 MESS:00:00:06.456998:0: dtparam: spi=on
  6.47 MESS:00:00:06.472415:0: dtparam: audio=on
  6.47 MESS:00:00:06.478406:0: Unknown dtparam 'audio' - ignored
  6.00 Read /overlays/vc4-kms-v3d-pi5.dtbo bytes     3330 hnd 0x77f2
  6.54 MESS:00:00:06.542327:0: Loaded overlay 'vc4-kms-v3d-pi5'
  6.69 Read /overlays/uart0-pi5.dtbo bytes      627 hnd 0x77bf
  6.68 MESS:00:00:06.686075:0: Loaded overlay 'uart0-pi5'
  6.02 Read /overlays/disable-bt-pi5.dtbo bytes      271 hnd 0x7654
  6.71 MESS:00:00:06.711396:0: Loaded overlay 'disable-bt-pi5'
  6.03 Read /cmdline.txt bytes       45 hnd 0xb0f7
  6.80 MESS:00:00:06.805129:0: Read command line from file 'cmdline.txt':
  6.81 MESS:00:00:06.811556:0: 'console=serial0,115200 mode=test-irq-latency'
  7.03 MESS:00:00:07.033778:0: RPM 4523, max RPM 4523
  7.10 BMD "armstub8-2712.bin" not found
  7.10 fs_open: 'armstub8-2712.bin' 
  7.11 Loading 'kernel8.img' to 0x00000000 offset 0x200000
  7.26 Read kernel8.img bytes    49152 hnd 0xb128
  7.12 MESS:00:00:07.127693:0: Kernel relocated to 0x80000
  7.13 MESS:00:00:07.132825:0: Device tree loaded to 0x2e4e3100 (size 0x13ee5)
temporis stage0: boot OK
temporis stage0: Board: rpi5
temporis stage0: CPU: cortex-a72 (rustc target aarch64-unknown-none-softfloat)
temporis stage0: CurrentEL=1 (expect 1 == EL1)
temporis stage0: gic: GICD_TYPER=0x0000fc69 GICD_IIDR=0x0200143b ISENABLER0=0x4000ffff ISPENDR0=0x00000000
temporis stage0: gic: GICC_IIDR=0x0202143b GICC_CTLR=0x00000001 GICC_PMR=0x000000f0 CNTP_CTL_EL0=0x0000000000000000
temporis stage0: arch-timer-post-rearm CNTP_CTL_EL0=0x0000000000000001 CNTP_CVAL_EL0=0x0000000000546eb8 CNTPCT_EL0=0x0000000000536f9f
[0.112536] 0: ready
irq-latency: RT-3 summary (Omnissiah measures; incense forbidden)
irq-latency: samples=512
irq-latency: board=rpi5 (authoritative for this rite)
irq-latency: timer=arch CNTP_CVAL_EL0 one-shot vs min(earliest_sleeper,periodic) rearm
irq-latency: delivery = CNTPCT_EL0@irq_dispatch_pre_on_timer_tick - CNTP_CVAL_EL0@same
irq-latency: wake_to_thread = CNTPCT_EL0@thread_resume - CNTPCT_EL0@irq_entry
irq-latency: timer_PPI_path=GIC-400_Group1_IRQ (IGROUPR0=all-1, GICC_IAR acknowledge)
irq-latency: delivery_ticks min=116 mean=124 p99=147 max=161
irq-latency: delivery (representative mean) ticks=124 ns~=2296
irq-latency: wake_to_thread_ticks min=625 mean=637 p99=650 max=654
irq-latency: wake_to_thread (representative mean) ticks=637 ns~=11796
irq-latency: logger=async_uart_queue (idle drains); no per-sample UART in IRQ path
irq-latency: VERDICT=COMPLETE

pi5-full-rite: ok (flash + test-irq-latency harness on serial (Pi 5, RT-3a))
pi5-full-rite: PI5_AUTOMATED_RITE=1 (machine-spirit / CI acknowledgment in use)
   Compiling kernel v0.1.0 (/Users/gigabito/src/rtos/kernel)
    Finished `release` profile [optimized] target(s) in 0.80s
pi5-full-rite: PI5_REMOTE_OBJCOPY=1 ELF=/Users/gigabito/src/rtos/target/aarch64-unknown-none-softfloat/release/kernel -> root@10.90.1.120:/tmp/temporis_kernel.elf via aarch64-linux-gnu-objcopy
pi5-full-rite: sha256(staging on mgmt host after objcopy)=664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
pi5-full-rite: PI5_MIRROR_STANDARD_KERNELS=1 — will also flash kernel_2712.img + kernel8.img
pi5-full-rite: Ferrum — paste **raw serial** (+ scroll-evidence) into Tabularium rtos/meetings/rt-3a-latency
```

### Pi 5 run 2/3 — 2026-04-23T00:41:55Z (UTC)

```text
pi5-full-rite: PI5_HOST=root@10.90.1.120 BOOT_PART=/dev/sda1 SERIAL=/dev/ttyUSB0
pi5-full-rite[remote]: BOOT_DEV=/dev/sda1 REMOTE_IMG=/tmp/temporis_kernel.img MIRROR_PI5=1 PI5_FORCE_KERNEL8=0 PI5_CMDLINE_MODE_VAL_len=16 strip_mode=0 minimal_bm=1
{"jsonrpc":"","id":"1","result":{"err":null,"exitcode":0,"finished":true,"node":"cmod4","oid":"unit:lab/rl/2/2","out":null,"params":{"value":0},"priority":100,"status":"completed","svc":"eva.controller.modbus.rl2","time":{"accepted":1776905056.9731655,"completed":1776905057.0375354,"created":1776905056.9725401,"pending":1776905056.9733083,"running":1776905056.9733145},"uuid":"36f28e9d-e163-4415-a080-854378ca6ce9"}}
Devboard is OFF, card connected to the host at /dev/sda
pi5-full-rite[remote]: sha256(staged)=664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1 expect=664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
NAME  SIZE FSTYPE LABEL
sda1  512M vfat   bootfs
NAME        MAJ:MIN RM  SIZE RO TYPE MOUNTPOINTS
sda           8:0    1   58G  0 disk 
├─sda1        8:1    1  512M  0 part 
└─sda2        8:2    1  2.1G  0 part 
mmcblk0     179:0    0 29.8G  0 disk 
├─mmcblk0p1 179:1    0  512M  0 part /boot/firmware
└─mmcblk0p2 179:2    0 29.3G  0 part /
pi5-full-rite[remote]: FSTYPE(/dev/sda1)=vfat
pi5-full-rite[remote]: config.txt (enable_uart / arm_64bit / kernel hints):
arm_64bit=1
enable_uart=1
arm_64bit=1
kernel=kernel8.img
pi5-full-rite[remote]: cmdline.txt minimal bare-metal (console=serial0,115200 mode=…)
console=serial0,115200 mode=test-irq-latency 
pi5-full-rite[remote]: slot from config.txt kernel= → kernel8.img
pi5-full-rite[remote]: kernel images on boot partition (pre-flash):
-rwxr-xr-x 1 root root 49152 Apr 23 01:42 /mnt/temporis_pi5_rite/kernel_2712.img
-rwxr-xr-x 1 root root 49152 Apr 23 01:42 /mnt/temporis_pi5_rite/kernel8.img
pi5-full-rite[remote]: target file: /mnt/temporis_pi5_rite/kernel8.img
pi5-full-rite[remote]: WARNING: firmware loads kernel8.img via config — kernel_2712.img on FAT may be stale
pi5-full-rite[remote]: mirroring image to kernel_2712.img and kernel8.img
-rwxr-xr-x 1 root root 49152 Apr 23 01:44 /mnt/temporis_pi5_rite/kernel8.img
pi5-full-rite[remote]: sha256(on FAT) kernel8.img=664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
pi5-full-rite[remote]: sha256(on FAT) kernel_2712.img=664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
pi5-full-rite[remote]: sha256(on FAT) kernel8.img=664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
pi5-full-rite[scroll-evidence]: paste with serial capture into Tabularium (pi-2 / ipc-pi5)
pi5-full-rite[scroll-evidence]: KERNEL_ON_FAT=kernel8.img
pi5-full-rite[scroll-evidence]: CONFIG_KERNEL_BASENAME=kernel8.img
pi5-full-rite[scroll-evidence]: MIRROR_STANDARD_KERNELS=1
pi5-full-rite[scroll-evidence]: SHA256_PRIMARY_ON_FAT=664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
pi5-full-rite[scroll-evidence]: ls_kernel_star_img:
-rwxr-xr-x 1 root root 49152 Apr 23 01:44 /mnt/temporis_pi5_rite/kernel_2712.img
-rwxr-xr-x 1 root root 49152 Apr 23 01:44 /mnt/temporis_pi5_rite/kernel8.img
pi5-full-rite[scroll-evidence]: sha256_each_kernel_img:
pi5-full-rite[scroll-evidence]:   kernel_2712.img 664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
pi5-full-rite[scroll-evidence]:   kernel8.img 664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
pi5-full-rite[scroll-evidence]: config.txt (enable_uart / arm_64bit / kernel):
arm_64bit=1
enable_uart=1
arm_64bit=1
kernel=kernel8.img
pi5-full-rite[scroll-evidence]: cmdline.txt (FAT → firmware bootargs; first 400 bytes):
console=serial0,115200 mode=test-irq-latency

pi5-full-rite[scroll-evidence]: compare sha256_each_kernel_img — mismatched sibling + WARNING above means two different kernels on FAT (meeting pi-2 / Ferrum)
{"jsonrpc":"","id":"1","result":{"err":null,"exitcode":0,"finished":true,"node":"cmod4","oid":"unit:lab/rl/2/2","out":null,"params":{"value":1},"priority":100,"status":"completed","svc":"eva.controller.modbus.rl2","time":{"accepted":1776905062.7680862,"completed":1776905062.8324733,"created":1776905062.7674801,"pending":1776905062.7683053,"running":1776905062.7683113},"uuid":"58c6878d-08ce-4f79-948b-380efab5528c"}}
Devboard is ON
pi5-full-rite[remote]: devboard on — serial capture follows (stage0 banner is one-shot)
pi5-full-rite[remote]: PI5_DEVBOARD_RESET cold cycle before serial capture
RP1_UART 0000001c00030000
  4.80 MESS:00:00:04.803335:0: board: boardrev c04171 otp c04171
  4.09 Read /config.txt bytes     1403 hnd 0xab51
  4.81 MESS:00:00:04.816240:0: Initial voltage 800000 temp 40577
  5.01 MESS:00:00:05.016714:0: avs_2712: AVS pred 8606 860600 temp 42226
  5.02 MESS:00:00:05.020312:0: vpred 860 mV +0
  5.02 MESS:00:00:05.024524:0: over-voltage idle: 0 avs: 100600 delta: 0 (0x00000000)
  5.65 MESS:00:00:05.656182:0: FB framebuffer_swap 1
  5.67 MESS:00:00:05.675936:0: Select resolution HDMI0/2 hotplug 0 max_mode 2
  5.68 MESS:00:00:05.680002:0: Select resolution HDMI1/2 hotplug 0 max_mode 2
  5.69 Loading 'initramfs8' to 0x00000000 offset 0x0
  6.85 Read initramfs8 bytes 11569550 hnd 0x8e1b
  6.24 MESS:00:00:06.243985:0: initramfs (initramfs8) loaded to 0x2e4f7000 (size 0xb0898e)
  6.24 MESS:00:00:06.249222:0: dtb_file 'bcm2712-rpi-5-b.dtb'
  6.25 Loading 'bcm2712-rpi-5-b.dtb' to 0x00000000 offset 0x100
  6.68 Read bcm2712-rpi-5-b.dtb bytes    80218 hnd 0xeb
  6.10 Read /overlays/overlay_map.dtb bytes     5255 hnd 0x772a
  6.20 Read /overlays/bcm2712d0.dtbo bytes     1491 hnd 0x7619
  6.34 MESS:00:00:06.345507:0: Loaded overlay 'bcm2712d0'
  6.41 PCIEx1: PWR 0 DET_WAKE 0
  6.32 Read /config.txt bytes     1403 hnd 0xab51
  6.43 MESS:00:00:06.434079:0: dtparam: i2c_arm=on
  6.45 MESS:00:00:06.450428:0: dtparam: i2s=on
  6.45 MESS:00:00:06.456184:0: Unknown dtparam 'i2s' - ignored
  6.45 MESS:00:00:06.458954:0: dtparam: spi=on
  6.47 MESS:00:00:06.474372:0: dtparam: audio=on
  6.48 MESS:00:00:06.480363:0: Unknown dtparam 'audio' - ignored
  6.02 Read /overlays/vc4-kms-v3d-pi5.dtbo bytes     3330 hnd 0x77f2
  6.54 MESS:00:00:06.544304:0: Loaded overlay 'vc4-kms-v3d-pi5'
  6.71 Read /overlays/uart0-pi5.dtbo bytes      627 hnd 0x77bf
  6.68 MESS:00:00:06.688255:0: Loaded overlay 'uart0-pi5'
  6.04 Read /overlays/disable-bt-pi5.dtbo bytes      271 hnd 0x7654
  6.71 MESS:00:00:06.713605:0: Loaded overlay 'disable-bt-pi5'
  6.05 Read /cmdline.txt bytes       45 hnd 0xb140
  6.80 MESS:00:00:06.807263:0: Read command line from file 'cmdline.txt':
  6.81 MESS:00:00:06.813687:0: 'console=serial0,115200 mode=test-irq-latency'
  7.03 MESS:00:00:07.035904:0: RPM 4603, max RPM 4603
  7.11 BMD "armstub8-2712.bin" not found
  7.12 fs_open: 'armstub8-2712.bin' 
  7.11 Loading 'kernel8.img' to 0x00000000 offset 0x200000
  7.28 Read kernel8.img bytes    49152 hnd 0xb171
  7.13 MESS:00:00:07.130357:0: Kernel relocated to 0x80000
  7.13 MESS:00:00:07.135490:0: Device tree loaded to 0x2e4e3100 (size 0x13ee5)
temporis stage0: boot OK
temporis stage0: Board: rpi5
temporis stage0: CPU: cortex-a72 (rustc target aarch64-unknown-none-softfloat)
temporis stage0: CurrentEL=1 (expect 1 == EL1)
temporis stage0: gic: GICD_TYPER=0x0000fc69 GICD_IIDR=0x0200143b ISENABLER0=0x4000ffff ISPENDR0=0x00000000
temporis stage0: gic: GICC_IIDR=0x0202143b GICC_CTLR=0x00000001 GICC_PMR=0x000000f0 CNTP_CTL_EL0=0x0000000000000000
temporis stage0: arch-timer-post-rearm CNTP_CTL_EL0=0x0000000000000001 CNTP_CVAL_EL0=0x0000000000546ed1 CNTPCT_EL0=0x0000000000536fb6
[0.112537] 0: ready
irq-latency: RT-3 summary (Omnissiah measures; incense forbidden)
irq-latency: samples=512
irq-latency: board=rpi5 (authoritative for this rite)
irq-latency: timer=arch CNTP_CVAL_EL0 one-shot vs min(earliest_sleeper,periodic) rearm
irq-latency: delivery = CNTPCT_EL0@irq_dispatch_pre_on_timer_tick - CNTP_CVAL_EL0@same
irq-latency: wake_to_thread = CNTPCT_EL0@thread_resume - CNTPCT_EL0@irq_entry
irq-latency: timer_PPI_path=GIC-400_Group1_IRQ (IGROUPR0=all-1, GICC_IAR acknowledge)
irq-latency: delivery_ticks min=116 mean=124 p99=151 max=163
irq-latency: delivery (representative mean) ticks=124 ns~=2296
irq-latency: wake_to_thread_ticks min=625 mean=637 p99=650 max=653
irq-latency: wake_to_thread (representative mean) ticks=637 ns~=11796
irq-latency: logger=async_uart_queue (idle drains); no per-sample UART in IRQ path
irq-latency: VERDICT=COMPLETE

pi5-full-rite: ok (flash + test-irq-latency harness on serial (Pi 5, RT-3a))
pi5-full-rite: PI5_AUTOMATED_RITE=1 (machine-spirit / CI acknowledgment in use)
    Finished `release` profile [optimized] target(s) in 0.23s
pi5-full-rite: PI5_REMOTE_OBJCOPY=1 ELF=/Users/gigabito/src/rtos/target/aarch64-unknown-none-softfloat/release/kernel -> root@10.90.1.120:/tmp/temporis_kernel.elf via aarch64-linux-gnu-objcopy
pi5-full-rite: sha256(staging on mgmt host after objcopy)=664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
pi5-full-rite: PI5_MIRROR_STANDARD_KERNELS=1 — will also flash kernel_2712.img + kernel8.img
pi5-full-rite: Ferrum — paste **raw serial** (+ scroll-evidence) into Tabularium rtos/meetings/rt-3a-latency
```

### Pi 5 run 3/3 — 2026-04-23T00:41:55Z (UTC)

```text
pi5-full-rite: PI5_HOST=root@10.90.1.120 BOOT_PART=/dev/sda1 SERIAL=/dev/ttyUSB0
pi5-full-rite[remote]: BOOT_DEV=/dev/sda1 REMOTE_IMG=/tmp/temporis_kernel.img MIRROR_PI5=1 PI5_FORCE_KERNEL8=0 PI5_CMDLINE_MODE_VAL_len=16 strip_mode=0 minimal_bm=1
{"jsonrpc":"","id":"1","result":{"err":null,"exitcode":0,"finished":true,"node":"cmod4","oid":"unit:lab/rl/2/2","out":null,"params":{"value":0},"priority":100,"status":"completed","svc":"eva.controller.modbus.rl2","time":{"accepted":1776905196.1230588,"completed":1776905196.1888974,"created":1776905196.1221604,"pending":1776905196.123389,"running":1776905196.1233978},"uuid":"5dd6b5c9-2c74-4d4f-b65d-dd108280638d"}}
Devboard is OFF, card connected to the host at /dev/sda
pi5-full-rite[remote]: sha256(staged)=664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1 expect=664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
NAME  SIZE FSTYPE LABEL
sda1  512M vfat   bootfs
NAME        MAJ:MIN RM  SIZE RO TYPE MOUNTPOINTS
sda           8:0    1   58G  0 disk 
├─sda1        8:1    1  512M  0 part 
└─sda2        8:2    1  2.1G  0 part 
mmcblk0     179:0    0 29.8G  0 disk 
├─mmcblk0p1 179:1    0  512M  0 part /boot/firmware
└─mmcblk0p2 179:2    0 29.3G  0 part /
pi5-full-rite[remote]: FSTYPE(/dev/sda1)=vfat
pi5-full-rite[remote]: config.txt (enable_uart / arm_64bit / kernel hints):
arm_64bit=1
enable_uart=1
arm_64bit=1
kernel=kernel8.img
pi5-full-rite[remote]: cmdline.txt minimal bare-metal (console=serial0,115200 mode=…)
console=serial0,115200 mode=test-irq-latency 
pi5-full-rite[remote]: slot from config.txt kernel= → kernel8.img
pi5-full-rite[remote]: kernel images on boot partition (pre-flash):
-rwxr-xr-x 1 root root 49152 Apr 23 01:44 /mnt/temporis_pi5_rite/kernel_2712.img
-rwxr-xr-x 1 root root 49152 Apr 23 01:44 /mnt/temporis_pi5_rite/kernel8.img
pi5-full-rite[remote]: target file: /mnt/temporis_pi5_rite/kernel8.img
pi5-full-rite[remote]: WARNING: firmware loads kernel8.img via config — kernel_2712.img on FAT may be stale
pi5-full-rite[remote]: mirroring image to kernel_2712.img and kernel8.img
-rwxr-xr-x 1 root root 49152 Apr 23 01:46 /mnt/temporis_pi5_rite/kernel8.img
pi5-full-rite[remote]: sha256(on FAT) kernel8.img=664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
pi5-full-rite[remote]: sha256(on FAT) kernel_2712.img=664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
pi5-full-rite[remote]: sha256(on FAT) kernel8.img=664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
pi5-full-rite[scroll-evidence]: paste with serial capture into Tabularium (pi-2 / ipc-pi5)
pi5-full-rite[scroll-evidence]: KERNEL_ON_FAT=kernel8.img
pi5-full-rite[scroll-evidence]: CONFIG_KERNEL_BASENAME=kernel8.img
pi5-full-rite[scroll-evidence]: MIRROR_STANDARD_KERNELS=1
pi5-full-rite[scroll-evidence]: SHA256_PRIMARY_ON_FAT=664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
pi5-full-rite[scroll-evidence]: ls_kernel_star_img:
-rwxr-xr-x 1 root root 49152 Apr 23 01:46 /mnt/temporis_pi5_rite/kernel_2712.img
-rwxr-xr-x 1 root root 49152 Apr 23 01:46 /mnt/temporis_pi5_rite/kernel8.img
pi5-full-rite[scroll-evidence]: sha256_each_kernel_img:
pi5-full-rite[scroll-evidence]:   kernel_2712.img 664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
pi5-full-rite[scroll-evidence]:   kernel8.img 664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
pi5-full-rite[scroll-evidence]: config.txt (enable_uart / arm_64bit / kernel):
arm_64bit=1
enable_uart=1
arm_64bit=1
kernel=kernel8.img
pi5-full-rite[scroll-evidence]: cmdline.txt (FAT → firmware bootargs; first 400 bytes):
console=serial0,115200 mode=test-irq-latency

pi5-full-rite[scroll-evidence]: compare sha256_each_kernel_img — mismatched sibling + WARNING above means two different kernels on FAT (meeting pi-2 / Ferrum)
{"jsonrpc":"","id":"1","result":{"err":null,"exitcode":0,"finished":true,"node":"cmod4","oid":"unit:lab/rl/2/2","out":null,"params":{"value":1},"priority":100,"status":"completed","svc":"eva.controller.modbus.rl2","time":{"accepted":1776905201.9038653,"completed":1776905201.9659317,"created":1776905201.9032736,"pending":1776905201.9040337,"running":1776905201.9040413},"uuid":"2cb13aa6-bc5e-4329-be20-a9fc21e470c0"}}
Devboard is ON
pi5-full-rite[remote]: devboard on — serial capture follows (stage0 banner is one-shot)
pi5-full-rite[remote]: PI5_DEVBOARD_RESET cold cycle before serial capture
RP1_UART 0000001c00030000
  4.80 MESS:00:00:04.802376:0: board: boardrev c04171 otp c04171
  4.08 Read /config.txt bytes     1403 hnd 0xab51
  4.81 MESS:00:00:04.815296:0: Initial voltage 800000 temp 42776
  5.01 MESS:00:00:05.015778:0: avs_2712: AVS pred 8664 866400 temp 42226
  5.01 MESS:00:00:05.019377:0: vpred 866 mV +0
  5.02 MESS:00:00:05.023589:0: over-voltage idle: 0 avs: 106400 delta: 0 (0x00000000)
  5.65 MESS:00:00:05.655248:0: FB framebuffer_swap 1
  5.67 MESS:00:00:05.675003:0: Select resolution HDMI0/2 hotplug 0 max_mode 2
  5.67 MESS:00:00:05.679069:0: Select resolution HDMI1/2 hotplug 0 max_mode 2
  5.69 Loading 'initramfs8' to 0x00000000 offset 0x0
  6.84 Read initramfs8 bytes 11569550 hnd 0x8e1b
  6.24 MESS:00:00:06.243046:0: initramfs (initramfs8) loaded to 0x2e4f7000 (size 0xb0898e)
  6.24 MESS:00:00:06.248281:0: dtb_file 'bcm2712-rpi-5-b.dtb'
  6.25 Loading 'bcm2712-rpi-5-b.dtb' to 0x00000000 offset 0x100
  6.67 Read bcm2712-rpi-5-b.dtb bytes    80218 hnd 0xeb
  6.09 Read /overlays/overlay_map.dtb bytes     5255 hnd 0x772a
  6.19 Read /overlays/bcm2712d0.dtbo bytes     1491 hnd 0x7619
  6.34 MESS:00:00:06.344295:0: Loaded overlay 'bcm2712d0'
  6.41 PCIEx1: PWR 0 DET_WAKE 0
  6.31 Read /config.txt bytes     1403 hnd 0xab51
  6.43 MESS:00:00:06.432869:0: dtparam: i2c_arm=on
  6.44 MESS:00:00:06.449219:0: dtparam: i2s=on
  6.45 MESS:00:00:06.454976:0: Unknown dtparam 'i2s' - ignored
  6.45 MESS:00:00:06.457746:0: dtparam: spi=on
  6.47 MESS:00:00:06.473165:0: dtparam: audio=on
  6.47 MESS:00:00:06.479154:0: Unknown dtparam 'audio' - ignored
  6.01 Read /overlays/vc4-kms-v3d-pi5.dtbo bytes     3330 hnd 0x77f2
  6.54 MESS:00:00:06.543088:0: Loaded overlay 'vc4-kms-v3d-pi5'
  6.70 Read /overlays/uart0-pi5.dtbo bytes      627 hnd 0x77bf
  6.68 MESS:00:00:06.687007:0: Loaded overlay 'uart0-pi5'
  6.03 Read /overlays/disable-bt-pi5.dtbo bytes      271 hnd 0x7654
  6.71 MESS:00:00:06.712475:0: Loaded overlay 'disable-bt-pi5'
  6.04 Read /cmdline.txt bytes       45 hnd 0xb189
  6.80 MESS:00:00:06.806200:0: Read command line from file 'cmdline.txt':
  6.81 MESS:00:00:06.812621:0: 'console=serial0,115200 mode=test-irq-latency'
  7.03 MESS:00:00:07.034842:0: RPM 4675, max RPM 4675
  7.11 BMD "armstub8-2712.bin" not found
  7.11 fs_open: 'armstub8-2712.bin' 
  7.11 Loading 'kernel8.img' to 0x00000000 offset 0x200000
  7.27 Read kernel8.img bytes    49152 hnd 0xb1ba
  7.12 MESS:00:00:07.128750:0: Kernel relocated to 0x80000
  7.13 MESS:00:00:07.133882:0: Device tree loaded to 0x2e4e3100 (size 0x13ee5)
temporis stage0: boot OK
temporis stage0: Board: rpi5
temporis stage0: CPU: cortex-a72 (rustc target aarch64-unknown-none-softfloat)
temporis stage0: CurrentEL=1 (expect 1 == EL1)
temporis stage0: gic: GICD_TYPER=0x0000fc69 GICD_IIDR=0x0200143b ISENABLER0=0x4000ffff ISPENDR0=0x00000000
temporis stage0: gic: GICC_IIDR=0x0202143b GICC_CTLR=0x00000001 GICC_PMR=0x000000f0 CNTP_CTL_EL0=0x0000000000000000
temporis stage0: arch-timer-post-rearm CNTP_CTL_EL0=0x0000000000000001 CNTP_CVAL_EL0=0x0000000000546c08 CNTPCT_EL0=0x0000000000536cee
[0.112522] 0: ready
irq-latency: RT-3 summary (Omnissiah measures; incense forbidden)
irq-latency: samples=512
irq-latency: board=rpi5 (authoritative for this rite)
irq-latency: timer=arch CNTP_CVAL_EL0 one-shot vs min(earliest_sleeper,periodic) rearm
irq-latency: delivery = CNTPCT_EL0@irq_dispatch_pre_on_timer_tick - CNTP_CVAL_EL0@same
irq-latency: wake_to_thread = CNTPCT_EL0@thread_resume - CNTPCT_EL0@irq_entry
irq-latency: timer_PPI_path=GIC-400_Group1_IRQ (IGROUPR0=all-1, GICC_IAR acknowledge)
irq-latency: delivery_ticks min=115 mean=124 p99=154 max=160
irq-latency: delivery (representative mean) ticks=124 ns~=2296
irq-latency: wake_to_thread_ticks min=625 mean=637 p99=651 max=654
irq-latency: wake_to_thread (representative mean) ticks=637 ns~=11796
irq-latency: logger=async_uart_queue (idle drains); no per-sample UART in IRQ path
irq-latency: VERDICT=COMPLETE

pi5-full-rite: ok (flash + test-irq-latency harness on serial (Pi 5, RT-3a))
pi5-full-rite: PI5_AUTOMATED_RITE=1 (machine-spirit / CI acknowledgment in use)
    Finished `release` profile [optimized] target(s) in 0.24s
pi5-full-rite: PI5_REMOTE_OBJCOPY=1 ELF=/Users/gigabito/src/rtos/target/aarch64-unknown-none-softfloat/release/kernel -> root@10.90.1.120:/tmp/temporis_kernel.elf via aarch64-linux-gnu-objcopy
pi5-full-rite: sha256(staging on mgmt host after objcopy)=664ad75876413368f03c4394f757ed8bd10f7b0ddab8c6e6464be922253df3f1
pi5-full-rite: PI5_MIRROR_STANDARD_KERNELS=1 — will also flash kernel_2712.img + kernel8.img
pi5-full-rite: Ferrum — paste **raw serial** (+ scroll-evidence) into Tabularium rtos/meetings/rt-3a-latency
```

