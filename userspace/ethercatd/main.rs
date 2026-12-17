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
mod coe;
mod fixed;
mod master;
fn run(arg: u64) -> Result<(), u64> {
    let id = devfs::parse(arg).ok_or(3u64)?;
    phy::up()?;
    send(0, devfs::REGISTER | (BASE + id as u64))?;
    let mut master = master::Master {
        idx: 0,
        ctr: [[0; 2]; 255],
        end: 0,
    };
    loop {
        let peer = recv(0, u64::MAX)?;
        let h = create(1)?;
        let page = h.map(ReadWrite)?;
        if h.send_to(peer, ReadWrite).is_ok() {
            while let Ok(word) = recv(peer, u64::MAX) {
                let reply = master
                    .call(page, word)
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
