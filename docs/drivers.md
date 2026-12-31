# Driver SDK v1 · QEMU virt SMP / dynamic EL0

One exclusive controller lease per process, not per port or USB endpoint.
The leader owns management calls; threads share the process mappings.
Use separate processes for separate failure domains. No delegation. This
is a closed board profile, not device discovery or a generic PCI driver.
Only use with the matching QEMU virt/GICv3 layout and a trusted boot root.

## Run

    just test-drivers
    # or: python3 scripts/driver-smoke.py 3

The harness connects serial1 to a private Unix socket, keeping serial0
as the system console. user=drivers starts /sbin/drvinit, a test supervisor.
Without a byte peer the UART test times out. For a custom packaged supervisor
use drivers=virt dynroot=/sbin/your-root and TEMPORI_UART1 as a QEMU serial
backend. Without an explicit driver profile, driver ops return 8.

## Assignment

    let mut launch = launch;
    launch.held = true;
    let pid = launch.spawn(b"/sbin/uartd", 0)?;
    tempori::driver::grant(pid, tempori::driver::Device::Uart1)?;
    tempori::dynamic::resume(pid)?;

Only supervisor thread zero grants to a live, held, non-root leader by
full PID. Stop via kill and wait for reap before reissuing. Never reuse
a VA as authority. Exit, kill, fault and load failure release ownership.
Dynamic jobs currently use shared PEs only; SPI affinity follows the PE.

## IRQ and registers

    let (regs, irq) = tempori::driver::Uart1::bind()?;
    // Configure PL011 and enable its RX source before unmasking the GIC.
    irq.unmask()?;
    let event = irq.wait(deadline_ns)?;
    // Read MIS, service device and deassert the level source first.
    irq.ack(event)?;

See userspace/uartd/main.rs for full code. MMIO offsets in bytes, aligned
volatile u32, unsafe device protocol. Only UART1 at 0x09040000, one Device
RW/NX page. IRQ40 level-high is masked in EL1 before EOI/DIR; wait blocks
without polling or returns the latched event. Repeated wait is not a new
event. Duplicate/stale ack fails. Ack clears pending and rearms. Do not
ack an asserted source unless redelivery is intended. An unresponsive
driver cannot force redispatch without ack. Supervisor decides restart.
No general watchdog or rate limiter for an actively misbehaving driver.

## DMA

    let mut buf = tempori::driver::DmaBuffer::alloc(2)?;
    buf.fw_signature(4094, 4)?;
    // Read "QEMU" at offset 4094, spanning the page boundary.
    buf.free()?;

One contiguous pinned zeroed RW/NX buffer (1..64 pages). Explicit free
or process teardown; no automatic free on Rust drop. Raw pointers are
invalid after free. Serialize all access to data across device transfers.
The kernel owns the descriptor and bus address. Only coherent QEMU fw_cfg
selector 0 reads, 1..4 bytes, checked offset. Bounded completion polling
outside the transaction lock. Timeout poisons the device and quarantines
the allocation until reset. This is a synchronous control path, not RT I/O.
Reference: https://www.qemu.org/docs/master/specs/fw_cfg.html

## SVC 26 (x0 result / x1 error)

100 grant(pid,device), 1 UART1, 2 fw_cfg, 3 Virtio0, 4 Usb0; 101 bind UART1 -> VA;
102 unmask; 103 mask; 104 wait(absolute ns) -> event; 105 ack(event);
106 alloc(pages) -> VA; 107 fw_signature(offset,len) -> bytes; 108 free.
Usb0 ops 132–140: see [usb-leases](usb-leases.md).
Errors 2 busy, 3 bad argument/stale, 5 device error, 6 timeout, 7 stopped,
8 denied, 12 no frames. Inspect mapping kinds 5 MMIO and 6 DMA. Kernel
does not accept an EL0-supplied physical address, IOVA or arbitrary IRQ.

## USB host lease

`Device::Usb0` reuses the exclusive grant model. Bind pins a private DMA
pool, programs qemu-xhci BAR0 through the PCI host bridge read from the DTB,
and publishes the catalogue and bus addresses (`dma-ranges`). `USB_MAP` maps the
controller registers into the owner as EL0 Device memory. The controller IRQ
(PCI INTx on `virt`, ARMCTRL GPU IRQ 9 on Zero) wakes `wait`. There is no IOMMU,
so `Usb0` is a trusted-DMA lease. Release halts the controller.
Details and limits: [usb-leases](usb-leases.md).

## Before Ethernet (VirtIO)

For the separate opt-in VirtIO transport, DMA pool and split queues see [network](network.md).
The fw_cfg test transport is NOT a USB/Ethernet DMA API or an IOMMU.
