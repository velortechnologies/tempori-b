# Syscall map

AArch64 SVC #26, selector in x8. Check caller profile and grants. Service
IPC opcodes are not syscall numbers. Legacy ids stay fixed until ABI migration.
Reserve a slot here and add a named constant in `abi/syscalls.rs` in the same PR.
Use the same constant in kernel and SDK. No selector is a bare number.
A host test keeps the tables below equal to the registry.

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

Ranges include holes. Boot, static, bare and dynamic programs share the EL0
registry below. Only the `boot` table lists numbers with another meaning. This
is not a permission table.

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

## EL0 selectors

Boot, static, bare and dynamic programs share these names. A context can
refuse a selector. Refusal is not a second meaning. The kernel dispatchers
and the SDK wrappers use the name. The SDK wrappers take a typed `Selector`.

| ID | Name |
|---|---|
| 5 | `WRITE` |
| 6 | `EXIT` |
| 7 | `READ_BYTE` |
| 8 | `RAMFS_READ_DIR` |
| 9 | `SPAWN_WAIT` |
| 10 | `RAMFS_CHDIR` |
| 11 | `RAMFS_READ` |
| 12 | `TASK_SEND_WORD` |
| 13 | `TASK_TRY_RECV_WORD` |
| 14 | `TASK_RECV_WORD` |
| 16 | `TICKS` |
| 17 | `TASK_ID` |
| 18 | `TASK_SEND_BYTES` |
| 19 | `TASK_TRY_RECV_BYTES` |
| 20 | `TASK_RECV_BYTES` |
| 21 | `TASK_RECV_WORD_UNTIL` |
| 22 | `TASK_RECV_BYTES_UNTIL` |
| 23 | `TASK_CANCEL` |
| 24 | `TASK_STARTED` |
| 25 | `TASK_JOIN_UNTIL` |
| 26 | `CLOCK_NS` |
| 27 | `TASK_PRIORITY` |
| 30 | `HEAP_ALLOC` |
| 31 | `HEAP_FREE` |
| 32 | `HEAP_FREE_BYTES` |
| 33 | `HEAP_GROWTH_BYTES` |
| 40 | `CAP_ISSUE` |
| 41 | `CAP_REVOKE` |
| 42 | `CAP_SEND` |
| 43 | `CAP_TRY_RECV` |
| 44 | `CAP_COPY_SEND` |
| 50 | `PROC_SPAWN_SIGNAL` |
| 51 | `PROC_KILL` |
| 52 | `PROC_WAIT` |
| 53 | `PROC_SIGNAL` |
| 54 | `PROC_WAIT_SIGNAL` |
| 55 | `PROC_PID` |
| 56 | `PROC_INFO` |
| 57 | `PROC_ENTRY` |
| 58 | `PROC_AUTHORIZE_ISSUER` |
| 60 | `PROC_SPAWN_STACK` |
| 61 | `PROC_SPAWN` |
| 62 | `PROC_RESUME` |
| 63 | `PROC_SEND` |
| 64 | `PROC_RECV` |
| 65 | `SCHED_YIELD` |
| 66 | `SCHED_SLEEP_UNTIL` |
| 67 | `SCHED_PREEMPTIONS` |
| 68 | `SCHED_TIMER_IRQS` |
| 69 | `PROC_GRANT_KILL` |
| 70 | `PROC_SEND_UNTIL` |
| 71 | `THREAD_SPAWN` |
| 72 | `THREAD_JOIN` |
| 73 | `THREAD_DETACH` |
| 74 | `THREAD_CANCEL` |
| 75 | `THREAD_RESUME` |
| 76 | `THREAD_ID` |
| 77 | `THREAD_CANCELLED` |
| 78 | `FUTEX_WAIT` |
| 79 | `FUTEX_LOCK_WAIT` |
| 80 | `FUTEX_WAKE` |
| 81 | `PROC_GRANT_CPU` |
| 82 | `CPU_ID` |
| 83 | `SHM_CREATE` |
| 84 | `SHM_GRANT` |
| 85 | `SHM_MAP` |
| 86 | `SHM_UNMAP` |
| 87 | `SHM_REVOKE` |
| 88 | `SHM_CLOSE` |
| 89 | `SHM_PAGES` |
| 90 | `INSPECT_SYSTEM` |
| 91 | `INSPECT_MEMORY` |
| 92 | `INSPECT_PROCESS` |
| 93 | `INSPECT_THREAD` |
| 94 | `INSPECT_HEAP` |
| 95 | `INSPECT_MAPPING` |
| 96 | `INSPECT_SCHEDULER` |
| 97 | `INSPECT_IRQ` |
| 98 | `INSPECT_THREAD_STATS` |
| 100 | `DRIVER_GRANT` |
| 101 | `UART_BIND` |
| 102 | `IRQ_UNMASK` |
| 103 | `IRQ_MASK` |
| 104 | `IRQ_WAIT` |
| 105 | `IRQ_ACK` |
| 106 | `DMA_ALLOC` |
| 107 | `DMA_FW_SIGNATURE` |
| 108 | `DMA_FREE` |
| 109 | `VIRTIO_BIND` |
| 110 | `VIRTIO_READ` |
| 111 | `VIRTIO_WRITE` |
| 112 | `VIRTIO_QUEUE` |
| 113 | `VIRTIO_DESCRIPTOR` |
| 114 | `VIRTIO_WAIT` |
| 115 | `VIRTIO_RESET` |
| 116 | `BARE_GRANT` |
| 117 | `BARE_ATTACH` |
| 118 | `WAIT_ANY` |
| 119 | `SHM_SEND` |
| 120 | `VFS_READ_DIR` |
| 121 | `VFS_READ` |
| 122 | `VFS_REPLY` |
| 123 | `BARE_CONTROL` |
| 124 | `CONSOLE_NEXT` |
| 125 | `CONSOLE_REPLY` |
| 126 | `HEADER_GRANT` |
| 127 | `HEADER_GPIO` |
| 128 | `HEADER_I2C` |
| 129 | `PROC_CONNECT` |
| 130 | `HEADER_GENET` |
| 131 | `HEADER_SDIO` |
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
| 144 | `PEER_NOTIFY` |
| 145 | `PEER_ALIVE` |
| 149 | `VFS_READLINK` |
| 150 | `FD_INSPECT` |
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

## `native` selectors (EL1 gate)

EL1 tasks use SVC #26 with these numbers (`kernel/src/native.rs`).
The EL0 table does not apply to them. Mail 12-15 exist on SMP boards.

| ID | Name |
|---|---|
| 0 | `YIELD` |
| 1 | `SLEEP` |
| 2 | `POLL` |
| 3 | `SEND` |
| 4 | `RECV` |
| 12 | `MAIL_SEND` |
| 13 | `MAIL_RECV` |
| 14 | `MAIL_WAIT` |
| 15 | `MAIL_WAIT_TASK` |

## `boot` selectors (boot context)

The boot context (`dispatch_init` in `kernel/src/el0.rs`) serves these numbers.
The same numbers have a different meaning in the EL0 table above. A boot program
uses the `boot` name. Do not use these names in a task or dynamic program.

| ID | Name |
|---|---|
| 12 | `SDK_PATH_GET` |
| 13 | `SDK_PATH_SET` |
| 14 | `SHELL_METRIC` |
| 124 | `CONSOLE_REQUEST` |

Evidence for each split. Both dispatcher arms are named.

| Number | Boot name | Boot arm | EL0 name | Other arm |
|---|---|---|---|---|
| 12 | `SDK_PATH_GET` | `el0.rs` `(native::GATE, 12)` | `TASK_SEND_WORD` | `primary.rs` `job_call` `12..=14` |
| 13 | `SDK_PATH_SET` | `el0.rs` `(native::GATE, 13)` | `TASK_TRY_RECV_WORD` | `primary.rs` `job_call` `12..=14` |
| 14 | `SHELL_METRIC` | `el0.rs` `(native::GATE, 14)` | `TASK_RECV_WORD` | `primary.rs` `job_call` `12..=14` |
| 124 | `CONSOLE_REQUEST` | `el0.rs` `(native::GATE, 124)` | `CONSOLE_NEXT` | `dynamic.rs` `invoke` `124 \| 125` |
