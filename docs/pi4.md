# Raspberry Pi 4 Model B rev 1.5 (BCM2711)

Single-core EL1 bring-up. Build with the project's AArch64 toolchain:

    RTOS_BOARD=rpi4 cargo build -p kernel --release --target aarch64-unknown-none-softfloat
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

GPIO14/15 PL011 115200 8N1. First physical run: boot OK, CurrentEL=1,
GICD_TYPER=0x0000fc67, GICC_IIDR=0x0202143b, ready. No later task
output observed. This does not verify timer interrupts, scheduling, SMP
or userspace. Initrd intentionally not enabled.
