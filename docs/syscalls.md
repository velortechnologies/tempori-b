# Syscall map

AArch64 SVC #26, selector in x8. Check caller profile and grants. Service
IPC opcodes are not syscall numbers. Legacy ids stay fixed until ABI migration.
Reserve a slot here and add a named constant in `abi/syscalls.rs` in the same PR.
Use the same constant in kernel and SDK. No new literal selectors.

## Allocation

Each future group has 512 slots (7 group bits, 9 operation bits within the
16-bit allocation space). Do not truncate x8. Only USB uses its new block
today. Unlisted slots and blocks are reserved, not available by default.

| Block (hex) | Owner |
|---|---|
| 0000-01FF | Legacy / system |
| 0200-03FF | Processes and threads |
| 0400-05FF | Scheduler and RT |
| 0600-07FF | Memory and SHM |
| 0800-09FF | IPC and signals |
| 0A00-0BFF | FD and bpoll |
| 0C00-0DFF | VFS |
| 0E00-0FFF | Time |
| 1000-11FF | Capabilities |
| 1200-13FF | Bare cores |
| 2000-21FF | Drivers, MMIO and IRQ |
| 2200-23FF | DMA |
| 2400-25FF | PCI |
| 2600-27FF | USB |
| 2800-29FF | GPIO, I2C and SPI |
| FE00-FFFF | Experimental and debug |

## Legacy reservations (decimal)

Ranges include holes. Different boot, static, bare and dynamic contexts
can interpret a selector differently. This is not a permission table.

| IDs | Owner or context |
|---|---|
| 0-11 | Runtime, console, exit, shell VFS and launch |
| 12-29 | IPC, scheduling, metrics, clock and priority |
| 30-39 | Heap and reserved |
| 40-49 | Capabilities and reserved |
| 50-62 | Process lifecycle |
| 63-70 | IPC, signals, scheduling and supervision |
| 71-82 | Threads, futex, process control and CPU |
| 83-89, 119 | SHM |
| 90-99 | Inspection and reserved |
| 100-108 | Driver grants, IRQ and DMA |
| 109-115 | VirtIO |
| 116-118 | Bare links and wait-any |
| 120-125 | Boot VFS, bare management and console |
| 126-131 | Header drivers and grants |
| 132-143 | FD and bpoll |
| 144-145 | Peer notification and liveness |
| 146-148 | Reserved |
| 149-150 | Boot readlink and descriptor inspection |
| 151-511 | Reserved |

## Shared selectors

| ID | Name |
|---|---|
| 132 | `FD_CREATE` |
| 133 | `POLL_ADD` |
| 134 | `POLL_MOD` |
| 135 | `POLL_DEL` |
| 136 | `POLL_WAIT` |
| 137 | `POLL_EVENT` |
| 138 | `FD_CLOSE` |
| 139 | `FD_READ` |
| 140 | `FD_WRITE` |
| 141 | `PIPE_PEER` |
| 142 | `FILE_OPEN` |
| 143 | `FILE_READ` |
| 0x2600 | `USB_BIND` |
| 0x2601 | `USB_COUNT` |
| 0x2602 | `USB_INFO` |
| 0x2603 | `USB_MAP` |
| 0x2605 | `USB_BUS` |
| 0x2606 | `USB_WAIT` |
| 0x2607 | `USB_RESET` |
| 0x2608 | `USB_ACK` |

USB 0x2604 is reserved. Rebuild usbd with its matching kernel. The old
experimental USB 132-140 assignments conflict with FD and are not aliases.
