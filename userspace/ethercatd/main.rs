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
        let tag = recv(0, u64::MAX)?;
        let peer = tag & !(BENCH_SESSION | BENCH_STROKE);
        if tag & BENCH_SESSION != 0 {
            let permit = if tag & BENCH_STROKE != 0 {
                // Deployment policy is immutable for this ELF. No CLI/SDO override.
                let Some(profile) =
                    option_env!("TEMPORI_TGZD_COMMISSIONED").and_then(fixed::bench::Profile::parse)
                else {
                    let _ = send(peer, BENCH_REPLY | (32 << 32));
                    continue;
                };
                Some(profile)
            } else {
                None
            };
            let mut beat =
                |seq: u64, end: u64| send(peer, seq).is_ok() && recv(peer, end) == Ok(seq);
            if !beat(0, now() + 250_000_000) {
                continue;
            }
            let result = master.bench(permit, beat);
            let word = match result {
                Ok(pos) => pos as u32 as u64,
                Err(e) => (e & 0x7fffffff) << 32,
            };
            let _ = send(peer, BENCH_REPLY | word);
            continue;
        }
        if tag != peer {
            continue;
        }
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
