//! BCM2711 Arasan, not the boot eMMC2 controller. PIO only.
use super::*;
const H: usize = 0xfe30_0000;
const M: usize = 0xfe00_b880;
#[repr(C, align(64))]
struct Mail([u32; 16]);
static mut MSG: Mail = Mail([0; 16]);
static INFLIGHT: A = A::new(0);
fn power(high: bool) -> Result<u64, u64> {
    state(true, high)?;
    let actual = state(false, !high)?;
    if actual != high as u64 {
        return Err(34);
    }
    Ok(0)
}
fn state(set: bool, high: bool) -> Result<u64, u64> {
    // VC firmware expander GPIO 1 (WL_ON). Never expose general property requests.
    if INFLIGHT.swap(1, AcqRel) != 0 {
        return Err(2);
    }
    let p = (&raw mut MSG) as usize;
    let token = (p as u32) | 0xc0000008;
    unsafe {
        (&raw mut MSG).write_volatile(Mail([
            32,
            0,
            if set { 0x38041 } else { 0x30041 },
            8,
            0,
            129,
            high as u32,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ]));
        asm!("dc civac, {}","dsb sy",in(reg)p,options(nostack));
    }
    for _ in 0..100_000 {
        if read(M + 0x38) & 0x80000000 != 0 {
            continue;
        }
        write(M + 0x20, token);
        for _ in 0..200_000 {
            if read(M + 0x18) & 0x40000000 != 0 {
                continue;
            }
            if read(M) != token {
                continue;
            }
            unsafe { asm!("dc ivac, {}","dsb sy",in(reg)p,options(nostack)) }
            let ans = unsafe { (&raw const MSG).read_volatile() }.0;
            INFLIGHT.store(0, Release);
            if ans[1] != 0x80000000 {
                return Err(31);
            }
            if ans[5] != 0 {
                return Err(33);
            }
            if !set {
                return Ok(ans[6] as u64);
            }
            return Ok(0);
        }
        // Quarantine a timed-out buffer: firmware might still write it.
        return Err(6);
    }
    INFLIGHT.store(0, Release);
    Err(6)
}
pub(super) fn stop() {
    write(H + 0x38, 0);
    write(H + 0x34, 0);
    write(H + 0x2c, 1 << 24);
}
pub(super) fn call(op: u64, off: u64, value: u64) -> Result<u64, u64> {
    if value > u32::MAX as u64 {
        return Err(3);
    }
    let v = value as u32;
    match (op, off) {
        (2, 0) if v <= 1 => return power(v != 0),
        (2, 1) => {
            for pin in 34..=39 {
                pull(pin, if pin == 34 { 0 } else { 1 });
                mode(pin, 7)
            }
        }
        (0, 0x08 | 0x10 | 0x20 | 0x24 | 0x28 | 0x2c | 0x30 | 0x40 | 0xfc) => {
            return Ok(read(H + off as usize) as u64);
        }
        (1, 0x04) if v >> 16 == 1 && (1..=512).contains(&(v & 65535)) => write(H + 4, v),
        (1, 0x08 | 0x20 | 0x30 | 0x34) => write(H + off as usize, v),
        (1, 0x28) if v & !0xf06 == 0 => write(H + 0x28, v),
        (1, 0x2c) if v & !0x070fffc5 == 0 => write(H + 0x2c, v),
        (1, 0x0c) if matches!(v >> 24, 0 | 3 | 5 | 7 | 52 | 53) && v & 0x00c0ffef == 0 => {
            write(H + 12, v)
        }
        _ => return Err(8),
    }
    Ok(0)
}
