#![no_std]
#![no_main]
mod frame;
#[path = "../genetd/phy.rs"]
mod phy;
use tempori::{
    devfs,
    dynamic::*,
    ethercat::*,
    exit,
    header::genet,
    process::now,
    shm::{Access::ReadWrite, create},
};
fn exchange(page: *mut u8, word: u64, idx: u8) -> Result<u16, u64> {
    let cmd = word as u8;
    let n = (word >> 40) as usize;
    if !valid(cmd, n) {
        return Err(3);
    }
    let mut tx = [0; 1514];
    let mut rx = [0; 1514];
    let len = frame::encode(&mut tx, phy::MAC, idx, cmd, (word >> 8) as u32, n);
    core::sync::atomic::fence(core::sync::atomic::Ordering::Acquire);
    unsafe { core::ptr::copy_nonoverlapping(page, tx.as_mut_ptr().add(26), n) }
    genet::send(&tx[..len])?;
    let end = now() + 80_000_000;
    while now() < end {
        let size = genet::receive(&mut rx)?;
        if let Some(wc) = frame::response(&rx[..size], &tx, n) {
            unsafe { core::ptr::copy_nonoverlapping(rx.as_ptr().add(26), page.add(2048), n) }
            core::sync::atomic::fence(core::sync::atomic::Ordering::Release);
            return Ok(wc);
        }
    }
    Err(6)
}
fn run(arg: u64) -> Result<(), u64> {
    let id = devfs::parse(arg).ok_or(3u64)?;
    phy::up()?;
    send(0, devfs::REGISTER | (BASE + id as u64))?;
    let mut idx = 0u8;
    loop {
        let peer = recv(0, u64::MAX)?;
        let h = create(1)?;
        let page = h.map(ReadWrite)?;
        if h.send_to(peer, ReadWrite).is_ok() {
            while let Ok(word) = recv(peer, u64::MAX) {
                idx = idx.wrapping_add(1);
                let reply = exchange(page, word, idx)
                    .map(u64::from)
                    .unwrap_or_else(|e| e << 32);
                if send(peer, reply).is_err() {
                    break;
                }
            }
        }
        h.close()?;
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(args: *const u64) -> ! {
    exit(run(unsafe { args.read_unaligned() }).err().unwrap_or(0))
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(212)
}
