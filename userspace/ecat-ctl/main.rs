#![no_std]
#![no_main]
use tempori::{dynamic::recv, ethercat::*, exit, process::now, write};
fn hex(mut v: u64, n: usize) {
    let mut b = [0; 16];
    for i in (0..n).rev() {
        b[i] = b"0123456789abcdef"[(v & 15) as usize];
        v >>= 4
    }
    write(&b[..n])
}
fn dec(v: u16) {
    if v >= 10 {
        dec(v / 10)
    }
    write(&[b'0' + (v % 10) as u8])
}
fn status(ec: &mut Ethercat, pos: u8) -> Result<(), u64> {
    let s = ec.state(pos)?;
    write(b"pos=");
    dec(pos as u16);
    write(b" ");
    write(match s.raw & 15 {
        1 => b"INIT",
        2 => b"PRE-OP",
        4 => b"SAFE-OP",
        8 => b"OP (observed)",
        _ => b"unknown",
    });
    write(b" AL=");
    hex(s.raw as u64, 4);
    write(b" code=");
    hex(s.code as u64, 4);
    write(b"\n");
    Ok(())
}
fn run(arg: u64) -> Result<(), u64> {
    let [id, op, p, lo, hi, sub, len, _] = arg.to_le_bytes();
    if id > 9 || len > 4 {
        return Err(3);
    }
    let data = if op == 9 {
        recv(0, now() + 400_000_000)?.to_le_bytes()
    } else {
        [0; 8]
    };
    let mut path = *b"/dev/ethercat0";
    path[13] += id;
    let mut ec = unsafe { Ethercat::open(core::str::from_utf8(&path).unwrap())? };
    let index = u16::from_le_bytes([lo, hi]);
    match op {
        10..=12 => {
            ec.start_cycle()?;
            let initial = ec.snapshot()?;
            if op == 12 {
                write(b"OP: exiting client\n");
                return Ok(());
            }
            if op == 11 {
                tempori::dynamic::sleep_until(now() + 120_000_000);
                if !matches!(ec.snapshot(), Err(17)) {
                    return Err(17);
                }
                write(b"lease expired\n");
                return status(&mut ec, 0);
            }
            let mut last = initial.sequence;
            for _ in 0..50 {
                ec.publish(&initial.output)?;
                tempori::dynamic::sleep_until(now() + 10_000_000);
                let snapshot = ec.snapshot()?;
                if snapshot.sequence <= last
                    || snapshot.wkc != [1, 1]
                    || snapshot.output != initial.output
                {
                    return Err(5);
                }
                last = snapshot.sequence;
            }
            let final_image = ec.snapshot()?;
            ec.stop_cycle()?;
            write(b"OP bytes=");
            dec(final_image.size as u16);
            write(b" seq=");
            hex(final_image.sequence, 8);
            write(b" WKC=1/1 missed=");
            hex(final_image.missed as u64, 8);
            write(b" status=");
            for i in [20, 24] {
                hex(
                    u32::from_le_bytes(final_image.input[i..i + 4].try_into().unwrap()) as u64,
                    8,
                );
                write(b" ")
            }
            write(b"\n");
            status(&mut ec, 0)?;
        }
        1..=6 => {
            if (4..=6).contains(&op) {
                let state = match op {
                    4 => BusState::Init,
                    5 => BusState::PreOp,
                    _ => BusState::SafeOp,
                };
                ec.set_state(state)?;
            }
            let count = ec.scan()?;
            write(b"devices=");
            dec(count);
            write(b"\n");
            if op == 1 {
                return Ok(());
            }
            if count > 255 {
                return Err(3);
            }
            for i in 0..count as u8 {
                status(&mut ec, i)?;
                if op == 2 {
                    let d = ec.device(i)?;
                    for (name, v) in [
                        (b" vendor=".as_slice(), d.vendor),
                        (b" product=", d.product),
                        (b" rev=", d.revision),
                        (b" serial=", d.serial),
                    ] {
                        write(name);
                        hex(v as u64, 8)
                    }
                    write(b"\n station=");
                    hex(d.station as u64, 4);
                    write(b" alias=");
                    hex(d.alias as u64, 4);
                    write(b" mbx=");
                    hex(d.protocols as u64, 4);
                    write(b" features=");
                    hex(d.features as u64, 4);
                    write(b"\n")
                }
            }
        }
        7 => status(&mut ec, p)?,
        8 => {
            let mut b = [0; 4];
            let n = ec.sdo_read(p, index, sub, &mut b)?;
            write(b"SDO bytes: ");
            for v in &b[..n] {
                hex(*v as u64, 2);
                write(b" ")
            }
            write(b"\n")
        }
        9 => {
            ec.sdo_write(p, index, sub, &data[..len as usize])?;
            write(b"SDO acknowledged\n")
        }
        _ => return Err(3),
    }
    Ok(())
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(args: *const u64) -> ! {
    if let Err(e) = run(unsafe { args.read_unaligned() }) {
        write(b"ecat-ctl: error 0x");
        hex(e, 8);
        write(b"\n");
        exit(1)
    }
    exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(214)
}
