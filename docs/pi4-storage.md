# Pi 4 storage discovery (R&D, not a release)

This is an opt-in hardware probe, not a filesystem or a boot-volume driver.
The normal profile does not touch the controllers. Use a test board and a
backed-up boot volume. Do not boot QEMU fixture clients on physical media.

From the repo root, with the bare metal toolchain installed:

    RTOS_BOARD=rpi4 cargo build -p kernel --features smp --release --locked --target aarch64-unknown-none-softfloat
    aarch64-linux-gnu-objcopy -O binary target/aarch64-unknown-none-softfloat/release/kernel target/probe.img
    python3 scripts/pi4-storage.py

Use target/probe.img as the kernel, target/pi4-storage/storage.tar as initramfs,
the board's firmware-patched DTB and this command line:

    smp=4 user=usb storage=probe

Do not deploy the intermediate initrd.tar. The discovery archive excludes
blkread; usbinit skips the fixture check. This is not a write-protection
mechanism: the existing USB service supports writes by other clients.

Acceptance: the same serial boot must show a nonzero microSD blocks512
(from SD CMD9, CSD v1/v2, CMD8-capable cards) and usbinit registering
/bird/dev/sda with a nonzero block count (SCSI capacity). The SD probe
does not publish an MMC device, mount anything or read user sectors.

Scope: BCM2711 simple buses, one downstream PCIe link, 64-bit xHCI BAR0,
INTx, CPU RAM starting at zero, translated PCI DMA window. The discovery
profile uses a bounded 64-page pool; scratch count comes from HCSPARAMS2.
The USB owner is trusted; no IOMMU. Not a general PCI enumerator.
Hardware verified with a high speed BOT device behind a USB hub.
