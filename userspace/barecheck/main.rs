#![no_std]
#![no_main]
use core::arch::asm;
use tempori_bare_sdk::exit;
fn call(op: u64) -> (u64, u64) {
    let (a, b);
    unsafe { asm!("svc #26",in("x8")op,inlateout("x0")0u64=>a,inlateout("x1")0u64=>b) }
    (a, b)
}
#[unsafe(no_mangle)]
unsafe extern "C" fn _start(args: *const u64) -> ! {
    let id = unsafe { args.read_unaligned() };
    if id == 0 || call(82) != (id, 0) {
        exit(1)
    }
    for op in [0, 1, 2, 5, 12, 30, 61, 71, 83, 90] {
        if call(op) != ((-38i64) as u64, 38) {
            exit(2)
        }
    }
    let start = call(26).0;
    while call(26).0 - start < 20_000_000 {
        for _ in 0..1024 {
            core::hint::spin_loop()
        }
    }
    if call(82) != (id, 0) {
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
