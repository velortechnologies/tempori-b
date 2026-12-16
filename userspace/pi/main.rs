#![no_std]
#![no_main]
use core::arch::asm;
fn call(op: u64, mut word: u64) -> u64 {
    unsafe {
        asm!("svc #26",in("x8") op,inlateout("x0") word);
    }
    word
}
fn exit(status: u64) -> ! {
    call(6, status);
    loop {
        core::hint::spin_loop()
    }
}
fn receive(expected: u64) {
    loop {
        match call(13, 0) {
            0 => core::hint::spin_loop(),
            v if v == expected => return,
            _ => exit(1),
        }
    }
}
fn send(word: u64) {
    if call(12, word) != 0 {
        exit(2)
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(args: *const u8) -> ! {
    let (id, fault) = unsafe { (*args, *args.add(1)) };
    if unsafe { *args.add(2) } != 0 {
        if id == 1 {
            loop {
                core::hint::spin_loop()
            }
        }
        while call(16, 0) == 0 {
            core::hint::spin_loop()
        }
        exit(0)
    }
    for n in 1..=1000u64 {
        let q = (n << 32) | u32::from_le_bytes(*b"\xd0\xbf\xd1\x96") as u64;
        let reply = q | (1 << 63);
        match id {
            1 => {
                send(q);
                receive(reply);
            }
            2 => {
                receive(q);
                send(reply);
            }
            _ => exit(3),
        }
    }
    if fault != 0 && id == 2 {
        unsafe {
            asm!("str xzr, [x0]",in("x0") 0x1_0000_0000u64);
        }
        exit(4)
    }
    exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(5)
}
