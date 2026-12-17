#![no_std]
#![no_main]
use core::arch::asm;

fn call(op: u64, mut arg: u64, len: u64) -> u64 {
    unsafe {
        asm!("svc #26", in("x8") op, inlateout("x0") arg, in("x1") len);
    }
    arg
}

fn exit(status: u64) -> ! {
    call(6, status, 0);
    loop {
        core::hint::spin_loop();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    let msg = *b"zero-el0: hello\n";
    // Reject a kernel link VA (0x80000) before printing.
    if call(5, 0x80000, 8) != (-14i64) as u64 {
        exit(1);
    }
    if call(5, msg.as_ptr() as u64, msg.len() as u64) != msg.len() as u64 {
        exit(2);
    }
    exit(0)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(3)
}
