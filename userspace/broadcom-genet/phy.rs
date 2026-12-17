use tempori::{
    dynamic::sleep_until,
    header::genet::{self, read as r, write as w},
    process::now,
    write,
};
pub const MAC: [u8; 6] = [2, 0x54, 0x42, 4, 0, 15];
fn delay(us: u64) {
    sleep_until(now() + us * 1000)
}
fn mdio(reg: u64) -> Result<u64, u64> {
    w(0xe14, reg << 16)?;
    let end = now() + 5_000_000;
    loop {
        let v = r(0xe14)?;
        if v & 0x20000000 == 0 {
            return if v & 0x10000000 == 0 {
                Ok(v & 65535)
            } else {
                Err(10)
            };
        }
        if now() > end {
            return Err(6);
        }
    }
}
pub fn up() -> Result<(), u64> {
    for (o, v) in [
        (8, 2),
        (8, 0),
        (0x808, 0),
        (0x808, 0xa000),
        (0x808, 0),
        (0xd80, 7),
        (0xd80, 0),
    ] {
        w(o, v)?;
        delay(20)
    }
    w(0x814, 1536)?;
    w(0x300, r(0x300)? | 2)?;
    w(0x3b4, 1)?;
    w(4, 3)?;
    w(
        0x80c,
        u32::from_be_bytes(MAC[..4].try_into().unwrap()) as u64,
    )?;
    w(0x810, u16::from_be_bytes([MAC[4], MAC[5]]) as u64)?;
    if matches!(mdio(2)?, 0 | 65535) {
        return Err(10);
    }
    let end = now() + 8_000_000_000;
    while mdio(1)? & 0x24 != 0x24 {
        if now() > end {
            return Err(6);
        }
        delay(50000)
    }
    let common = mdio(4)? & mdio(5)?;
    let speed = if mdio(9)? & 0x200 != 0 && mdio(10)? & 0x800 != 0 {
        write(b"broadcom-genet: PHY 1000 full\n");
        2
    } else if common & 0x100 != 0 {
        write(b"broadcom-genet: PHY 100 full\n");
        1
    } else if common & 0x40 != 0 {
        0
    } else {
        return Err(10);
    };
    w(0x8c, (r(0x8c)? & !0x20) | 0x10050)?;
    w(0x808, speed << 2)?;
    genet::setup()?;
    w(0x808, (speed << 2) | 3)?;
    Ok(())
}
