#![no_std]
#![no_main]
#[path = "../../abi/syscalls.rs"]
mod sysno;
use core::arch::asm;
use sysno::Selector;

fn call(op: Selector, mut arg: u64, len: u64) -> u64 {
    unsafe {
        asm!("svc #26",in("x8") op as u64,inlateout("x0") arg,in("x1") len);
    }
    arg
}
fn exit(status: u64) -> ! {
    call(Selector::EXIT, status, 0);
    loop {
        core::hint::spin_loop();
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    // Exercise the private EL0 stack and reject a kernel VA before printing.
    let msg = *b"Hello from userspace! Pi!\n";
    if call(Selector::WRITE, 0x40100000, 8) != (-14i64) as u64 {
        exit(1);
    }
    if call(Selector::WRITE, msg.as_ptr() as u64, msg.len() as u64) != msg.len() as u64 {
        exit(2);
    }
    #[cfg(fault_probe)]
    unsafe {
        asm!("str xzr, [x0]",in("x0") 0x1_0000_0000u64);
    }
    exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(3)
}
