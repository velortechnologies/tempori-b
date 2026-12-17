# Raspberry Pi 4 Model B rev 1.5 (BCM2711)

EL1 bring-up. Build with the project's AArch64 toolchain:

    RTOS_BOARD=rpi4 cargo build -p kernel --features smp --release --target aarch64-unknown-none-softfloat
    aarch64-linux-gnu-objcopy -O binary target/aarch64-unknown-none-softfloat/release/kernel bird4.img

FAT boot files: bird4.img plus start4.elf, fixup4.dat and bcm2711-rpi-4-b.dtb
from raspberrypi/firmware 65b6a5a78b5b8e9e9f1832ade0bb8749bca72c98 (boot/).
cmdline.txt: mode=regular. Tested config.txt:

    [all]
    arm_64bit=1
    enable_uart=1
    uart_2ndstage=1
    init_uart_clock=48000000
    gpio=14-15=a0
    enable_gic=1
    kernel=bird4.img
    kernel_address=0x80000
    auto_initramfs=0
    device_tree_address=0x800000
    initramfs bird.tar 0x1000000

Build the matching RAMFS from the repository root:

    ./run --pi4-ramfs smp=4 isolated=2 bare=3 barejob=3:/sbin/bareio user=bsh

Place target/bird.tar next to bird4.img. Put the arguments following
--pi4-ramfs in cmdline.txt (single line), replacing mode=regular above.
Use this DTB placement even for kernel-only boots: the initial identity map
covers 32 MiB. Keep kernel + stacks below 8 MiB and initrd below 32 MiB.
The allocator currently uses at most the first 128 MiB of the low bank.
No hotplug; BCM2711 firmware spin table (0xe0, 0xe8, 0xf0), GIC-400,
PL011 GPIO14/15 115200 8N1. Wait for bsh> before typing another command;
a long uninterrupted paste lost input bytes during service calls.

Physical validation (different profiles, rebuild RAMFS when changing apps):

* mode=test-scheduler: PPI30 rising, A/B sleep + wake, no SVC timer polling.
* mode=test-mmu-b mm=probe: high page, private words, expected abort recovered.
* smp=3 user=heap mm=probe: four jobs reclaimed.
* smp=4 isolated=2 dedicated=3 user=bsh: affinity, quiet dedicated interval,
  targeted SGI and 256 ping-pongs per peer.
* Above bare profile: barectl restart 3, running state and rising heartbeat
  under /bird/sys/bare/3; /bird/proc/self/status and /etc/hostname via vfsd.

No Pi peripheral drivers beyond the boot console, no RT latency qualification.
