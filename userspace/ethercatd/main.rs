#![no_std]
#![no_main]
mod frame;
#[path = "../broadcom-genet/phy.rs"]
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
mod cycle;
use tempori_tgz as fixed;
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
            master.session(peer, page);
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
