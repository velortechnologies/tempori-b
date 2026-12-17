#![no_std]
#![no_main]
use tempori::{driver::*, exit};
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(arg: *const u64) -> ! {
    assert!(Uart1::bind().err() == Some(8));
    assert!(grant(0, Device::FwCfg) == Err(8));
    assert!(DmaBuffer::alloc(0).err() == Some(3) && DmaBuffer::alloc(65).err() == Some(3));
    let mut b = DmaBuffer::alloc(2).unwrap();
    let mode = unsafe { arg.read_unaligned() };
    let pid = tempori::process::pid().unwrap();
    assert!(
        tempori::inspect::mappings(pid).any(|r| r.is_ok_and(|v| v.kind
            == tempori::inspect::Kind::Dma
            && v.base == b.as_ptr() as u64
            && v.flags == 6
            && v.bytes == 8192))
    );
    if mode == 2 {
        let stale = b.as_ptr();
        b.free().unwrap();
        unsafe { core::arch::asm!("ldrb w9,[{}]",in(reg)stale,out("x9") _,options(nostack)) };
        exit(225)
    }
    if mode == 3 {
        unsafe { core::arch::asm!("blr {}",in(reg)b.as_ptr(),clobber_abi("C")) }
        exit(226)
    }
    assert!(DmaBuffer::alloc(1).err() == Some(2));
    for n in 0..b.bytes() {
        assert_eq!(unsafe { b.as_ptr().add(n).read_volatile() }, 0)
    }
    assert_eq!(b.fw_signature(usize::MAX, 4), Err(3));
    assert_eq!(b.fw_signature(8189, 4), Err(3));
    for n in [0, 4094, 8188] {
        if b.fw_signature(n, 4) != Ok(4) {
            exit(213)
        }
        for (k, v) in b"QEMU".iter().enumerate() {
            if unsafe { b.as_ptr().add(n + k).read_volatile() } != *v {
                exit(214)
            }
        }
    }
    if unsafe { arg.read_unaligned() } == 1 {
        unsafe { core::arch::asm!("brk #3", options(noreturn)) }
    }
    b.free().unwrap();
    let b = DmaBuffer::alloc(64).unwrap();
    assert_eq!(unsafe { b.as_ptr().read_volatile() }, 0);
    b.free().unwrap();
    exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(212)
}
