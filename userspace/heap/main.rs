#![no_std]
#![no_main]
use core::arch::asm;
fn svc(op: u64, mut x: u64, mut y: u64, len: u64) -> (u64, u64) {
    unsafe {
        asm!("svc #26",in("x8")op,inlateout("x0")x,inlateout("x1")y,in("x2")len);
    }
    (x, y)
}
fn take(n: u64, align: u64) -> u64 {
    svc(30, n, align, 0).0
}
fn free(p: u64) -> bool {
    svc(31, p, 0, 0).0 == 1
}
fn left() -> u64 {
    svc(32, 0, 0, 0).0
}
fn exit(code: u64) -> ! {
    svc(6, code, 0, 0);
    loop {
        core::hint::spin_loop()
    }
}
fn check(ok: bool, n: u64) {
    if !ok {
        exit(n)
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn _start(args: *const u8) -> ! {
    let id = svc(17, 0, 0, 0).0;
    let mode = unsafe { *args.add(2) };
    let peer = id ^ 1;
    check(
        left() == 4096 && take(0, 1) == 0 && take(8, 3) == 0 && take(u64::MAX, 1) == 0,
        1,
    );
    let p = take(4096, 4096);
    check(p == 0x1_0000_1000 && left() == 0 && take(1, 1) == 0, 2);
    unsafe {
        (p as *mut u64).write_volatile(0xaabb);
    }
    check(!free(p + 64) && !free(p + 1) && free(p) && !free(p), 3);
    let out = take(64, 64);
    let input = take(64, 64);
    check(
        out == p && input == p + 64 && unsafe { (out as *const u64).read_volatile() } == 0,
        4,
    );
    check(svc(18, out, peer, 65).1 == 5, 5);
    for seq in 0..256 {
        let own = (id << 32) | seq;
        unsafe { (out as *mut u64).write_volatile(own) }
        for side in 0..2 {
            if id % 2 == side {
                check(svc(18, out, peer, 8).1 == 0, 6)
            } else {
                check(svc(20, input, peer, 8) == (8, 0), 7);
                check(
                    unsafe { (input as *const u64).read_volatile() } == ((peer << 32) | seq),
                    8,
                )
            }
        }
        check(unsafe { (out as *const u64).read_volatile() } == own, 9);
    }
    check(free(out) && svc(18, out, peer, 8).1 == 5, 10);
    // Deliberately leave input allocated on both exit paths.
    if mode == 12 && id == 1 {
        unsafe { asm!("str xzr,[x0]",in("x0")0x1_0000_0000u64) };
        exit(11)
    }
    exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(12)
}
