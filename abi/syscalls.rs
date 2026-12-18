//! Shared by the kernel and standalone rustc SDK builds. See docs/syscalls.md.
//!
//! The top-level registry is the EL0 selector space. Boot, static, dynamic and bare
//! programs share one x8 number space at the EL0 gate. `native` is the EL1 gate.
//! `boot` holds the numbers that the boot context serves with another meaning.
#![allow(dead_code)]
mod sealed {
    pub trait Sealed {}
}
/// A typed selector. Wrappers take `impl Syscall`, so a bare number does not compile.
/// The trait is sealed: only the registry `Selector` enums implement it.
pub trait Syscall: Copy + sealed::Sealed {
    fn number(self) -> u64;
}
// Duplicate discriminants are a hard compile error even for different board profiles.
macro_rules! registry {
    ($trait:path, $sealed:path; $($name:ident = $value:expr,)*) => {
        #[allow(non_camel_case_types)]
        #[repr(u64)]
        #[derive(Clone, Copy)]
        pub enum Selector { $($name = $value,)* }
        impl $sealed for Selector {}
        impl $trait for Selector {
            fn number(self) -> u64 {
                self as u64
            }
        }
        $(pub const $name: u64 = Selector::$name as u64;)*
        pub const ALL: &[(&str, u64)] = &[$((stringify!($name), $name),)*];
    };
}
registry! {
    Syscall, sealed::Sealed;
    WRITE = 5,
    EXIT = 6,
    READ_BYTE = 7,
    RAMFS_READ_DIR = 8,
    SPAWN_WAIT = 9,
    RAMFS_CHDIR = 10,
    RAMFS_READ = 11,
    TASK_SEND_WORD = 12,
    TASK_TRY_RECV_WORD = 13,
    TASK_RECV_WORD = 14,
    TICKS = 16,
    TASK_ID = 17,
    TASK_SEND_BYTES = 18,
    TASK_TRY_RECV_BYTES = 19,
    TASK_RECV_BYTES = 20,
    TASK_RECV_WORD_UNTIL = 21,
    TASK_RECV_BYTES_UNTIL = 22,
    TASK_CANCEL = 23,
    TASK_STARTED = 24,
    TASK_JOIN_UNTIL = 25,
    CLOCK_NS = 26,
    TASK_PRIORITY = 27,
    HEAP_ALLOC = 30,
    HEAP_FREE = 31,
    HEAP_FREE_BYTES = 32,
    HEAP_GROWTH_BYTES = 33,
    CAP_ISSUE = 40,
    CAP_REVOKE = 41,
    CAP_SEND = 42,
    CAP_TRY_RECV = 43,
    CAP_COPY_SEND = 44,
    PROC_SPAWN_SIGNAL = 50,
    PROC_KILL = 51,
    PROC_WAIT = 52,
    PROC_SIGNAL = 53,
    PROC_WAIT_SIGNAL = 54,
    PROC_PID = 55,
    PROC_INFO = 56,
    PROC_ENTRY = 57,
    PROC_AUTHORIZE_ISSUER = 58,
    PROC_SPAWN_STACK = 60,
    PROC_SPAWN = 61,
    PROC_RESUME = 62,
    PROC_SEND = 63,
    PROC_RECV = 64,
    SCHED_YIELD = 65,
    SCHED_SLEEP_UNTIL = 66,
    SCHED_PREEMPTIONS = 67,
    SCHED_TIMER_IRQS = 68,
    PROC_GRANT_KILL = 69,
    PROC_SEND_UNTIL = 70,
    THREAD_SPAWN = 71,
    THREAD_JOIN = 72,
    THREAD_DETACH = 73,
    THREAD_CANCEL = 74,
    THREAD_RESUME = 75,
    THREAD_ID = 76,
    THREAD_CANCELLED = 77,
    FUTEX_WAIT = 78,
    FUTEX_LOCK_WAIT = 79,
    FUTEX_WAKE = 80,
    PROC_GRANT_CPU = 81,
    CPU_ID = 82,
    SHM_CREATE = 83,
    SHM_GRANT = 84,
    SHM_MAP = 85,
    SHM_UNMAP = 86,
    SHM_REVOKE = 87,
    SHM_CLOSE = 88,
    SHM_PAGES = 89,
    INSPECT_SYSTEM = 90,
    INSPECT_MEMORY = 91,
    INSPECT_PROCESS = 92,
    INSPECT_THREAD = 93,
    INSPECT_HEAP = 94,
    INSPECT_MAPPING = 95,
    INSPECT_SCHEDULER = 96,
    INSPECT_IRQ = 97,
    INSPECT_THREAD_STATS = 98,
    DRIVER_GRANT = 100,
    UART_BIND = 101,
    IRQ_UNMASK = 102,
    IRQ_MASK = 103,
    IRQ_WAIT = 104,
    IRQ_ACK = 105,
    DMA_ALLOC = 106,
    DMA_FW_SIGNATURE = 107,
    DMA_FREE = 108,
    VIRTIO_BIND = 109,
    VIRTIO_READ = 110,
    VIRTIO_WRITE = 111,
    VIRTIO_QUEUE = 112,
    VIRTIO_DESCRIPTOR = 113,
    VIRTIO_WAIT = 114,
    VIRTIO_RESET = 115,
    BARE_GRANT = 116,
    BARE_ATTACH = 117,
    WAIT_ANY = 118,
    SHM_SEND = 119,
    VFS_READ_DIR = 120,
    VFS_READ = 121,
    VFS_REPLY = 122,
    BARE_CONTROL = 123,
    CONSOLE_NEXT = 124,
    CONSOLE_REPLY = 125,
    HEADER_GRANT = 126,
    HEADER_GPIO = 127,
    HEADER_I2C = 128,
    PROC_CONNECT = 129,
    HEADER_GENET = 130,
    HEADER_SDIO = 131,
    FD_CREATE = 132,
    POLL_ADD = 133,
    POLL_MOD = 134,
    POLL_DEL = 135,
    POLL_WAIT = 136,
    POLL_EVENT = 137,
    FD_CLOSE = 138,
    FD_READ = 139,
    FD_WRITE = 140,
    PIPE_PEER = 141,
    FILE_OPEN = 142,
    FILE_READ = 143,
    PEER_NOTIFY = 144,
    PEER_ALIVE = 145,
    VFS_READLINK = 149,
    FD_INSPECT = 150,
    USB_BIND = 0x2600,
    USB_COUNT = 0x2601,
    USB_INFO = 0x2602,
    USB_MAP = 0x2603,
    USB_BUS = 0x2605,
    USB_WAIT = 0x2606,
    USB_RESET = 0x2607,
    USB_ACK = 0x2608,
}

// Kernel dispatchers match these groups as ranges. A gap or a move fails the build.
const _: () = {
    assert!(SHM_PAGES - SHM_CREATE == 6);
    assert!(INSPECT_THREAD_STATS - INSPECT_SYSTEM == 8);
    assert!(DMA_FREE - DRIVER_GRANT == 8);
    assert!(VIRTIO_RESET - VIRTIO_BIND == 6);
    assert!(HEADER_I2C - HEADER_GRANT == 2);
    assert!(FILE_READ - FD_CREATE == 11);
    assert!(TASK_RECV_WORD - TASK_SEND_WORD == 2);
    assert!(TASK_RECV_BYTES_UNTIL - TASK_SEND_BYTES == 4);
    assert!(TASK_JOIN_UNTIL - TASK_CANCEL == 2);
    assert!(HEAP_GROWTH_BYTES - HEAP_ALLOC == 3);
    assert!(CAP_COPY_SEND - CAP_ISSUE == 4);
    assert!(PROC_AUTHORIZE_ISSUER - PROC_SPAWN_SIGNAL == 8);
    assert!(THREAD_RESUME - THREAD_JOIN == 3);
};

/// EL1 gate (`kernel/src/native.rs`). Tasks that run at EL1 use these numbers.
pub mod native {
    registry! {
        super::Syscall, super::sealed::Sealed;
        YIELD = 0,
        SLEEP = 1,
        POLL = 2,
        SEND = 3,
        RECV = 4,
        MAIL_SEND = 12,
        MAIL_RECV = 13,
        MAIL_WAIT = 14,
        MAIL_WAIT_TASK = 15,
    }
}

/// Boot context (`kernel/src/el0.rs` `dispatch_init`). The numbers here mean something
/// else in the task context (`kernel/src/primary.rs` `job_call`) or in the dynamic one
/// (`kernel/src/primary/dynamic.rs` `invoke`). A boot program uses these names.
pub mod boot {
    registry! {
        super::Syscall, super::sealed::Sealed;
        SDK_PATH_GET = 12,
        SDK_PATH_SET = 13,
        SHELL_METRIC = 14,
        CONSOLE_REQUEST = 124,
    }
}
