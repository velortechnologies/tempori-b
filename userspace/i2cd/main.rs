#![no_std]
#![no_main]
use tempori::{exit, header::controller::*, process::now};
const CONTROL: u64 = 0;
const STATUS: u64 = 4;
const LENGTH: u64 = 8;
const ADDRESS: u64 = 12;
const FIFO: u64 = 16;
fn clear() -> Result<(), u64> {
    write(CONTROL, 0x30)?;
    write(STATUS, 0x302)
}
fn phase(addr: u8, data: &mut [u8], rx: bool) -> Result<(), u64> {
    clear()?;
    write(ADDRESS, addr as u64)?;
    write(LENGTH, data.len() as u64)?;
    if !rx {
        for &v in data.iter() {
            write(FIFO, v as u64)?
        }
    }
    let end = now() + 20_000_000;
    write(CONTROL, 0x8080 | rx as u64)?;
    loop {
        let s = read(STATUS)?;
        if s & 0x100 != 0 {
            return Err(10);
        }
        if s & 0x200 != 0 || now() >= end {
            return Err(6);
        }
        if s & 2 != 0 {
            break;
        }
    }
    if rx {
        for v in data {
            if read(STATUS)? & 32 == 0 {
                return Err(11);
            }
            *v = read(FIFO)? as u8
        }
    }
    Ok(())
}
fn handle(r: u64) -> Result<u64, u64> {
    let mut b = r.to_le_bytes();
    let addr = b[0];
    let n = (b[1] & 15) as usize;
    let m = (b[1] >> 4) as usize;
    if !(8..=119).contains(&addr) || n > 6 || m > 7 || n + m == 0 {
        return Err(3);
    }
    if n > 0 {
        phase(addr, &mut b[2..2 + n], false)?
    }
    let mut out = [0; 8];
    if m > 0 {
        phase(addr, &mut out[..m], true)?
    }
    Ok(u64::from_le_bytes(out))
}
fn transfer(r: u64) -> Result<u64, u64> {
    let v = handle(r);
    clear()?;
    v
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(args: *const u64) -> ! {
    use tempori::{devfs, dynamic::*};
    let raw = unsafe { args.read_unaligned() };
    let id = if raw == 0 {
        None
    } else {
        Some(devfs::parse(raw).unwrap_or_else(|| exit(3)))
    };
    assert_eq!(gpio(22, 0, 0), Err(8));
    bsc_init().unwrap();
    write(20, 2500).unwrap();
    let Some(id) = id else { serve(transfer) };
    send(0, devfs::REGISTER | id as u64).unwrap();
    loop {
        let client = recv(0, u64::MAX).unwrap();
        if client == 0 || client == u64::MAX {
            exit(3)
        }
        while let Ok(req) = recv(client, u64::MAX) {
            let v = transfer(req).unwrap_or_else(|e| e.clamp(1, 255) << 56);
            if send(client, v).is_err() {
                break;
            }
        }
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(212)
}
