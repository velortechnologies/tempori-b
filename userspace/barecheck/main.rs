#![no_std]
#![no_main]
use core::arch::asm;
use tempori_bare_sdk::exit;
#[path = "../../abi/syscalls.rs"]
mod sysno;
use sysno::{Selector, Syscall, native};
fn call(op: impl Syscall) -> (u64, u64) {
    let (a, b);
    unsafe { asm!("svc #26",in("x8")op.number(),inlateout("x0")0u64=>a,inlateout("x1")0u64=>b) }
    (a, b)
}
fn refused(op: impl Syscall) {
    if call(op) != ((-38i64) as u64, 38) {
        exit(2)
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn _start(args: *const u64) -> ! {
    let id = unsafe { args.read_unaligned() };
    if id == 0 || call(Selector::CPU_ID) != (id, 0) {
        exit(1)
    }
    // The bare runtime refuses EL1 and EL0 selectors other than EXIT, CPU_ID and CLOCK_NS.
    for op in [
        native::Selector::YIELD,
        native::Selector::SLEEP,
        native::Selector::POLL,
    ] {
        refused(op);
    }
    for op in [
        Selector::WRITE,
        Selector::TASK_SEND_WORD,
        Selector::HEAP_ALLOC,
        Selector::PROC_SPAWN,
        Selector::THREAD_SPAWN,
        Selector::SHM_CREATE,
        Selector::INSPECT_SYSTEM,
    ] {
        refused(op);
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
