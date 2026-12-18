//! Peer process: reads LBA 0 of `/bird/dev/sda` through `usbd` and checks the smoke marker.
//!
//! The peer holds no `Usb0` lease. It opens the device endpoint through its supervisor, shares
//! one page with `usbd` and sends block requests as words. It prints the success line only
//! after the bytes match.
#![no_std]
#![no_main]

use tempori::{
    devfs::{OPEN, SDA_ID},
    dynamic::*,
    exit,
    process::now,
    shm::{self, Access},
    write,
};
use tempori_usb::block::{Reply, Request, Status};
use tempori_usb::bot::{SECTOR_SIZE, sector0_matches};

fn deadline() -> u64 {
    now() + 10_000_000_000
}

fn fail(msg: &[u8], code: u64) -> ! {
    write(msg);
    exit(code)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(_args: *const u64) -> ! {
    send(0, OPEN | SDA_ID).unwrap_or_else(|_| fail(b"blkread: open failed\n", 2));
    let server = recv(0, deadline()).unwrap_or_else(|_| fail(b"blkread: open failed\n", 2));
    if server == u64::MAX {
        fail(b"blkread: open denied\n", 3)
    }

    let region = shm::create(1).unwrap_or_else(|_| fail(b"blkread: shm create failed\n", 4));
    let page = region
        .map(Access::ReadWrite)
        .unwrap_or_else(|_| fail(b"blkread: shm map failed\n", 4));
    region
        .send_to(server, Access::ReadWrite)
        .unwrap_or_else(|_| fail(b"blkread: shm grant failed\n", 4));

    let req = Request::Read { lba: 0, blocks: 1 };
    // The token of the shared page may still wait in the slot of the server.
    send_until(server, u64::from(req), deadline())
        .unwrap_or_else(|_| fail(b"blkread: request failed\n", 5));
    let word = recv(server, deadline()).unwrap_or_else(|_| fail(b"blkread: no reply\n", 5));
    match Reply::try_from(word) {
        Ok(Reply {
            status: Status::Ok,
            len,
        }) if len as usize == SECTOR_SIZE => {}
        _ => fail(b"blkread: read failed\n", 5),
    }

    let mut sector = [0u8; SECTOR_SIZE];
    // SAFETY: the page is mapped for one 4 KiB page and `usbd` wrote one sector before the reply.
    unsafe { core::ptr::copy_nonoverlapping(page, sector.as_mut_ptr(), SECTOR_SIZE) };
    if !sector0_matches(&sector) {
        fail(b"blkread: sector0 mismatch\n", 6)
    }
    write(b"blkread: /bird/dev/sda lba0 OK\n");
    exit(0)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    write(b"blkread: panic\n");
    exit(236)
}
