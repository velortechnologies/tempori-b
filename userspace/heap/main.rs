#![no_std]
#![no_main]
extern crate alloc;
use alloc::{boxed::Box, string::String, vec::Vec};
use core::arch::asm;
use tempori::heap::{self, Heap};
#[global_allocator]
static HEAP: Heap = Heap;
fn svc(op: u64, mut x: u64, mut y: u64, len: u64) -> (u64, u64) {
    unsafe {
        asm!("svc #26",in("x8")op,inlateout("x0")x,inlateout("x1")y,in("x2")len);
    }
    (x, y)
}
fn take(n: u64, align: u64) -> u64 {
    heap::allocate(n as usize, align as usize) as u64
}
fn free(p: u64) -> bool {
    unsafe { heap::release(p as *mut u8) }
}
fn left() -> u64 {
    heap::free_bytes() as u64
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
    {
        let b = core::hint::black_box(Box::new(id + 42));
        let mut v = Vec::<u64>::new();
        v.try_reserve_exact(4).unwrap();
        v.push(*b);
        v.try_reserve_exact(40).unwrap();
        let mut name = String::new();
        name.push_str("Temporis");
        check(
            left() < 4096 && v[0] == id + 42 && core::hint::black_box(name.as_str()) == "Temporis",
            13,
        );
        check(v.try_reserve_exact(1024).is_err() && v[0] == id + 42, 14);
    }
    check(left() == 4096, 15);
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
