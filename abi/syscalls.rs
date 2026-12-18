//! Shared by the kernel and standalone rustc SDK builds. See docs/syscalls.md.
#![allow(dead_code)]
// Duplicate discriminants are a hard compile error even for different board profiles.
macro_rules! registry {
    ($($name:ident = $value:expr,)*) => {
        #[allow(non_camel_case_types)]
        #[repr(u64)]
        enum Selector { $($name = $value,)* }
        $(pub const $name: u64 = Selector::$name as u64;)*
    };
}
registry! {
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
    USB_BIND = 0x2600,
    USB_COUNT = 0x2601,
    USB_INFO = 0x2602,
    USB_MAP = 0x2603,
    USB_BUS = 0x2605,
    USB_WAIT = 0x2606,
    USB_RESET = 0x2607,
    USB_ACK = 0x2608,
}
