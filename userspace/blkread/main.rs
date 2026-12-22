//! Peer process: checks `/bird/dev/sda` through `usbd` and the SDK block client.
//!
//! The peer holds no `Usb0` lease. Each line is printed only after the bytes or the error match.
//! The write check needs a writable medium. On a protected one the peer requires the
//! `Protected` status and an untouched scratch area instead.
//!
//! With the start argument 1 the process stays: it reads LBA 0 in a loop. After an unplug it
//! requires the `Gone` status, also once a new disk is present, and then opens the new disk.
//!
//! With the start argument 2 the process starts a read and exits before the reply.
#![no_std]
#![no_main]

use tempori::{
    block::{BLOCK_LEN, MAX_BLOCKS, PAGE_LEN, Status},
    blockdev::{BlockDevice, Error},
    bpoll::{Bpoll, Event, READABLE, Token},
    devfs::SDA_ID,
    dynamic::sleep_until,
    exit,
    process::now,
    write,
};
use tempori_usb::bot::{SECTOR1_MARK, sector0_matches};

/// First block of the write check. Must match `scripts/qemu_usb.py` `SCRATCH_LBA`.
const SCRATCH_LBA: u32 = 64;
/// More than one request, and not a multiple of the page.
const SCRATCH_BLOCKS: usize = MAX_BLOCKS as usize + 3;
const SCRATCH_LEN: usize = SCRATCH_BLOCKS * BLOCK_LEN;
const TOKEN: Token = Token(1);

fn deadline() -> u64 {
    now() + 10_000_000_000
}

fn fail(msg: &[u8], code: u64) -> ! {
    write(b"blkread: ");
    write(msg);
    write(b"\n");
    exit(code)
}

/// Byte `i` of the write check. Must match `scripts/qemu_usb.py` `scratch_pattern()`.
fn pattern(i: usize) -> u8 {
    (i / BLOCK_LEN * 31 + i % 251) as u8
}

/// Reads one full page at LBA 0 while waiting in bpoll, then checks both markers.
fn check_read(dev: &mut BlockDevice) -> Result<(), Error> {
    let poll = Bpoll::new()?;
    poll.register(dev.fd(), TOKEN, READABLE)?;
    dev.start_read(0, MAX_BLOCKS, deadline())?;
    if dev.start_read(0, 1, deadline()) != Err(Error::Busy) {
        fail(b"second request accepted", 7)
    }
    let mut events = [Event::default()];
    if poll.wait(&mut events, deadline())? != 1
        || events[0].token != TOKEN
        || events[0].flags & READABLE == 0
    {
        fail(b"no bpoll event", 7)
    }
    let mut page = [0u8; PAGE_LEN];
    // The event promises a waiting reply, so an expired deadline must be enough.
    dev.finish(&mut page, 0)?;
    poll.close()?;
    if !sector0_matches(&page) || !page[BLOCK_LEN..].starts_with(SECTOR1_MARK) {
        fail(b"marker mismatch", 6)
    }
    write(b"blkread: /bird/dev/sda lba0 OK\n");
    write(b"blkread: page read via bpoll OK\n");
    Ok(())
}

fn check_range(dev: &mut BlockDevice) -> Result<(), Error> {
    let last = (dev.blocks() - 1) as u32;
    let mut block = [0u8; BLOCK_LEN];
    dev.read(last, &mut block, deadline())?;
    // `start_read` skips the check of the client, so the server must refuse.
    dev.start_read(last, 2, deadline())?;
    if dev.finish(&mut [0; 2 * BLOCK_LEN], deadline()) != Err(Error::Device(Status::Range)) {
        fail(b"read past the end accepted", 8)
    }
    write(b"blkread: range OK\n");
    Ok(())
}

/// Uses one buffer: the process has the default 16 KiB stack.
fn check_write(dev: &mut BlockDevice) -> Result<(), Error> {
    let mut data: [u8; SCRATCH_LEN] = core::array::from_fn(pattern);
    let written = dev.write(SCRATCH_LBA, &data, deadline());
    if written.is_ok() {
        dev.flush(deadline())?;
    }
    data.fill(0xff);
    dev.read(SCRATCH_LBA, &mut data, deadline())?;
    match written {
        Ok(()) if data.iter().enumerate().all(|(i, &b)| b == pattern(i)) => {
            write(b"blkread: write OK\n");
        }
        Ok(()) => fail(b"written data differs", 9),
        // The smoke image holds zeros in the scratch area.
        Err(Error::Device(Status::Protected)) if data.iter().all(|&b| b == 0) => {
            write(b"blkread: write protected OK\n");
        }
        Err(e) => return Err(e),
    }
    Ok(())
}

fn write_dec(mut v: u64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    write(&buf[i..]);
}

/// Reads in a loop until the disk is unplugged. The old session must stay refused.
fn hold_disk(dev: &mut BlockDevice) -> Result<(), Error> {
    write(b"blkread: hold open blocks=");
    write_dec(dev.blocks());
    write(b"\n");
    let mut block = [0u8; BLOCK_LEN];
    loop {
        match dev.read(0, &mut block, deadline()) {
            Ok(()) if sector0_matches(&block) => sleep_until(now() + 20_000_000),
            Ok(()) => fail(b"hold marker mismatch", 10),
            Err(Error::Device(Status::Gone)) => break,
            Err(e) => return Err(e),
        }
    }
    // By then the next disk can be present. It must not serve this session.
    sleep_until(now() + 1_000_000_000);
    match dev.read(0, &mut block, deadline()) {
        Err(Error::Device(Status::Gone)) => write(b"blkread: hold gone OK\n"),
        _ => fail(b"hold read after unplug", 11),
    };
    Ok(())
}

fn hold() -> Result<(), Error> {
    loop {
        match BlockDevice::open(SDA_ID, deadline()) {
            Ok(mut dev) => {
                hold_disk(&mut dev)?;
                dev.close(deadline())?;
            }
            Err(Error::Denied | Error::Device(Status::Gone)) => {
                sleep_until(now() + 100_000_000);
            }
            Err(e) => return Err(e),
        }
    }
}

/// Exits with a read in flight. The server must survive the loss of its client.
fn leave() -> Result<(), Error> {
    let mut dev = BlockDevice::open(SDA_ID, deadline())?;
    dev.start_read(0, MAX_BLOCKS, deadline())?;
    // The server must have started the transfer. On a slow medium it takes 2 s.
    sleep_until(now() + 500_000_000);
    write(b"blkread: left a read in flight\n");
    Ok(())
}

fn check() -> Result<(), Error> {
    let mut dev = BlockDevice::open(SDA_ID, deadline())?;
    check_read(&mut dev)?;
    check_range(&mut dev)?;
    check_write(&mut dev)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(args: *const u64) -> ! {
    // SAFETY: the kernel stores the start argument there.
    let result = match unsafe { args.read_unaligned() } {
        1 => hold(),
        2 => leave(),
        _ => check(),
    };
    match result {
        Ok(()) => exit(0),
        Err(Error::Denied) => fail(b"open denied", 3),
        Err(Error::Gone) => fail(b"server gone", 4),
        Err(Error::TimedOut) => fail(b"no reply", 5),
        Err(Error::Device(Status::Gone)) => fail(b"device gone", 5),
        Err(Error::Device(_)) => fail(b"request failed", 5),
        Err(_) => fail(b"client error", 2),
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    write(b"blkread: panic\n");
    exit(236)
}
