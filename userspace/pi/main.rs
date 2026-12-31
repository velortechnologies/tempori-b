#![no_std]
#![no_main]
#[path = "../../abi/syscalls.rs"]
mod sysno;
use core::arch::asm;
use sysno::Selector;
fn call(op: Selector, mut word: u64) -> u64 {
    unsafe {
        asm!("svc #26",in("x8") op as u64,inlateout("x0") word);
    }
    word
}
fn exit(status: u64) -> ! {
    call(Selector::EXIT, status);
    loop {
        core::hint::spin_loop()
    }
}
fn raw(op: Selector, mut word: u64, mut peer: u64) -> (u64, u64) {
    unsafe {
        asm!("svc #26",in("x8") op as u64,inlateout("x0") word,inlateout("x1") peer);
    }
    (word, peer)
}
fn packet(op: Selector, mut addr: u64, mut peer: u64, len: u64) -> (u64, u64) {
    unsafe {
        asm!("svc #26",in("x8") op as u64,inlateout("x0") addr,inlateout("x1") peer,in("x2") len);
    }
    (addr, peer)
}
fn transfer(op: Selector, word: u64, peer: u64) -> u64 {
    let (word, peer) = raw(op, word, peer);
    if peer != 0 {
        exit(2)
    }
    word
}
fn receive(expected: u64, peer: u64) {
    if transfer(Selector::TASK_RECV_WORD, 0, peer) != expected {
        exit(1)
    }
}
fn send(word: u64, peer: u64) {
    transfer(Selector::TASK_SEND_WORD, word, peer);
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(args: *const u8) -> ! {
    let (id, fault) = unsafe { (*args, *args.add(1)) };
    let demo = unsafe { *args.add(2) };
    if demo == 3 {
        if id == 1 {
            loop {
                core::hint::spin_loop()
            }
        }
        while call(Selector::TICKS, 0) == 0 {
            core::hint::spin_loop()
        }
        exit(0)
    }
    let me = call(Selector::TASK_ID, 0);
    let peer = me ^ 1;
    if demo == 6 {
        if raw(Selector::TASK_SEND_WORD, 1, me).1 != 3
            || raw(Selector::TASK_TRY_RECV_WORD, 0, u64::MAX).1 != 3
        {
            exit(6)
        }
        if me == 0 {
            if raw(Selector::TASK_TRY_RECV_WORD, 0, peer).1 != 1 {
                exit(7)
            }
            send(0, peer);
            receive(42, peer);
            if raw(Selector::TASK_RECV_WORD, 0, peer).1 != 4 {
                exit(8)
            }
        } else {
            receive(0, peer);
            send(42, peer);
        }
        exit(0)
    }
    if demo == 4 {
        let mut buf = [0u8; 256];
        let ptr = buf.as_mut_ptr() as u64;
        if packet(Selector::TASK_SEND_BYTES, ptr, peer, 257).1 != 5
            || packet(Selector::TASK_SEND_BYTES, 0, peer, 1).1 != 5
        {
            exit(9)
        }
        for n in 1..=1000u64 {
            let tag = (n as u8).wrapping_add((me / 2) as u8);
            for k in 0..2 {
                if me % 2 == k {
                    buf.fill(tag ^ (k as u8));
                    if packet(Selector::TASK_SEND_BYTES, ptr, peer, 256).1 != 0 {
                        exit(10)
                    }
                } else {
                    if n == 1 && packet(Selector::TASK_RECV_BYTES, ptr, peer, 255).1 != 5 {
                        exit(11)
                    }
                    let (len, status) = packet(Selector::TASK_RECV_BYTES, ptr, peer, 256);
                    if status != 0 {
                        exit(40 + status)
                    }
                    if len != 256 {
                        exit(39)
                    }
                    if buf.iter().any(|b| *b != tag ^ (k as u8)) {
                        exit(12)
                    }
                }
            }
        }
        exit(0)
    }
    for n in 1..=1000u64 {
        let q = ((me / 2) << 56) | (n << 32) | u16::from_le_bytes(*b"pi") as u64;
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
