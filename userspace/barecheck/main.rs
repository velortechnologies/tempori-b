#![no_std]
#![no_main]
use core::arch::asm;
use tempori_bare_sdk::exit;
#[path = "../../abi/syscalls.rs"]
mod sysno;
use sysno::{Selector, Syscall, native};
/// An EL1 or EL0 selector that the bare runtime must refuse.
#[derive(Clone, Copy)]
struct Refused(u64);
impl Syscall for Refused {
    fn number(self) -> u64 {
        self.0
    }
}
fn call(op: impl Syscall) -> (u64, u64) {
    let (a, b);
    unsafe { asm!("svc #26",in("x8")op.number(),inlateout("x0")0u64=>a,inlateout("x1")0u64=>b) }
    (a, b)
}
#[unsafe(no_mangle)]
unsafe extern "C" fn _start(args: *const u64) -> ! {
    let id = unsafe { args.read_unaligned() };
    if id == 0 || call(Selector::CPU_ID) != (id, 0) {
        exit(1)
    }
    for op in [
        native::Selector::YIELD as u64,
        native::Selector::SLEEP as u64,
        native::Selector::POLL as u64,
        Selector::WRITE as u64,
        Selector::TASK_SEND_WORD as u64,
        Selector::HEAP_ALLOC as u64,
        Selector::PROC_SPAWN as u64,
        Selector::THREAD_SPAWN as u64,
        Selector::SHM_CREATE as u64,
        Selector::INSPECT_SYSTEM as u64,
    ] {
        if call(Refused(op)) != ((-38i64) as u64, 38) {
            exit(2)
        }
    }
    let start = call(Selector::CLOCK_NS).0;
    while call(Selector::CLOCK_NS).0 - start < 20_000_000 {
        for _ in 0..1024 {
            core::hint::spin_loop()
        }
    }
    if call(Selector::CPU_ID) != (id, 0) {
        exit(3)
    }
    #[cfg(bare_fault)]
    unsafe {
        asm!("brk #1", options(noreturn))
    }
    #[cfg(not(bare_fault))]
    exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(4)
}
