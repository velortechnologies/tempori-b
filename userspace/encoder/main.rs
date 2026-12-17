#![no_std]
#![no_main]
// TGZD Native or CSP input preview. No output, state transition or SDO write.
use core::sync::atomic::{AtomicU64, Ordering::SeqCst};
use tempori::{
    dynamic::*,
    ethercat::*,
    exit,
    process::now,
    shm::{Access, Handle},
    write,
};
fn run() -> Result<(), u64> {
    let h = Handle::from_token(recv(0, u64::MAX)?)?;
    if h.pages()? != 1 {
        return Err(3);
    }
    let page = h.map(Access::ReadWrite)?;
    let words = unsafe { &*page.cast::<[AtomicU64; 6]>() };
    let mut ec = unsafe { Ethercat::open("/dev/ethercat0")? };
    let mut seq = 0;
    loop {
        let mut b = [0; 45];
        if ec.exchange(INPUT_ONLY, 0, &mut b)? != 1 {
            return Err(5);
        }
        let v = |i| u64::from_le_bytes(b[i..i + 8].try_into().unwrap());
        let (x, y, z) = if b[44] == 40 {
            let [a, b] = tempori_tgz::feedback(&b[..40]).ok_or(11u64)?;
            (
                a.position as i64 as u64,
                b.position as i64 as u64,
                a.status as u64 | ((b.status as u64) << 32),
            )
        } else {
            (v(0), v(8), v(20))
        };
        seq += 2;
        words[0].store(seq - 1, SeqCst);
        for (i, n) in [now(), x, y, z, b[44] as u64].into_iter().enumerate() {
            words[i + 1].store(n, SeqCst)
        }
        words[0].store(seq, SeqCst);
        if seq == 2 {
            send(0, 1)?;
        }
        sleep_until(now() + 50_000_000);
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    let e = run().unwrap_err();
    write(b"encoder: stopped\n");
    exit(e)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(190)
}
