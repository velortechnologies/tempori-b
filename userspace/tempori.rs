//! Local EL0 prototype. No dependency on a published SDK.
use core::arch::asm;
fn call(op: u64, mut x0: u64, x1: u64, x2: u64, x3: u64, x4: u64) -> i64 {
    unsafe {
        asm!("svc #26",in("x8") op,inlateout("x0") x0,in("x1") x1,in("x2") x2,in("x3") x3,in("x4") x4);
    }
    x0 as i64
}
pub fn write(bytes: &[u8]) {
    for chunk in bytes.chunks(256) {
        if call(5, chunk.as_ptr() as u64, chunk.len() as u64, 0, 0, 0) != chunk.len() as i64 {
            exit(2);
        }
    }
}
pub fn exit(status: u64) -> ! {
    call(6, status, 0, 0, 0, 0);
    loop {
        core::hint::spin_loop();
    }
}
pub fn read_byte() -> u8 {
    call(7, 0, 0, 0, 0, 0) as u8
}
pub fn read_dir(path: &[u8], index: u64, out: &mut [u8]) -> i64 {
    call(
        8,
        path.as_ptr() as u64,
        path.len() as u64,
        index,
        out.as_mut_ptr() as u64,
        out.len() as u64,
    )
}
