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
fn transfer(op: u64, mut word: u64, mut peer: u64) -> u64 {
    unsafe {
        asm!("svc #26",in("x8") op,inlateout("x0") word,inlateout("x1") peer);
    }
    if peer != 0 {
        exit(2)
    }
    word
}
fn receive(expected: u64, peer: u64) {
    if transfer(14, 0, peer) != expected {
        exit(1)
    }
}
fn send(word: u64, peer: u64) {
    transfer(12, word, peer);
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
    let me = call(17, 0);
    let peer = me ^ 1;
    for n in 1..=1000u64 {
        let q = (n << 32) | u32::from_le_bytes(*b"\xd0\xbf\xd1\x96") as u64;
        let reply = q | (1 << 63);
        match me % 2 + 1 {
            1 => {
                send(q, peer);
                receive(reply, peer);
            }
            2 => {
                receive(q, peer);
                send(reply, peer);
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
