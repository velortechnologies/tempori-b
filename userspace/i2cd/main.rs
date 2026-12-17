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
use tempori::dynamic::{Interrupt, wait_any};
fn irq(end: u64) -> Result<u64, u64> {
    wait_any([None, None], 0, Interrupt::I2c, end)?;
    let s = read(STATUS)?;
    if s & 0x100 != 0 {
        return Err(10);
    }
    if s & 0x200 != 0 {
        return Err(6);
    }
    Ok(s)
}
fn pause() {
    let t = now() + 6000;
    while now() < t {
        core::hint::spin_loop()
    }
}
fn recover() -> Result<(), u64> {
    clear()?;
    let result = (|| {
        write(0x110, 0)?;
        pause();
        for _ in 0..9 {
            let levels = line(0x10c)?;
            if levels & 2 == 0 {
                return Err(6);
            }
            if levels & 1 != 0 {
                break;
            }
            write(0x110, 2)?;
            pause();
            write(0x110, 0)?;
            pause();
        }
        if line(0x10c)? != 3 {
            return Err(6);
        }
        for mask in [2, 3, 1, 0] {
            write(0x110, mask)?;
            pause();
        }
        if line(0x10c)? != 3 {
            return Err(6);
        }
        Ok(())
    })();
    bsc_init()?;
    result
}
fn transaction(addr: u8, tx: &[u8], rx: &mut [u8]) -> Result<(), u64> {
    clear()?;
    if line(0x10c)? != 3 {
        recover()?
    }
    write(ADDRESS, addr as u64)?;
    let end = now() + 20_000_000;
    let combined = !tx.is_empty() && !rx.is_empty();
    line(0x104)?;
    if !tx.is_empty() {
        write(LENGTH, tx.len() as u64)?;
        if combined {
            write(CONTROL, 0x8280)?;
            let status = irq(end)?;
            if status & 5 != 5 || status & 2 != 0 {
                return Err(11);
            }
        }
        for &x in tx {
            write(FIFO, x as u64)?
        }
        if !combined {
            write(CONTROL, 0x8180)?
        }
    }
    if !rx.is_empty() {
        write(LENGTH, rx.len() as u64)?;
        write(CONTROL, 0x8181)?;
        if combined {
            line(0x104)?;
        }
    }
    if irq(end)? & 2 == 0 {
        return Err(11);
    }
    for v in rx {
        if read(STATUS)? & 32 == 0 {
            return Err(11);
        }
        *v = read(FIFO)? as u8
    }
    Ok(())
}
fn handle(r: u64) -> Result<u64, u64> {
    let b = r.to_le_bytes();
    let addr = b[0];
    let n = (b[1] & 15) as usize;
    let m = (b[1] >> 4) as usize;
    if !(8..=119).contains(&addr) || n > 6 || m > 7 || n + m == 0 {
        return Err(3);
    }
    let mut out = [0; 8];
    transaction(addr, &b[2..2 + n], &mut out[..m])?;
    Ok(u64::from_le_bytes(out))
}
fn transfer(r: u64) -> Result<u64, u64> {
    let v = handle(r);
    line(0x108)?;
    clear()?;
    if v == Err(6) && line(0x10c)? != 3 {
        recover()?
    }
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
