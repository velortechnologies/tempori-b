//! BCM2711 GENET v5. Fixed ring 16, immutable addresses, no DMA into
//! EL0 memory. Static private storage survives even an unresponsive MAC.
use super::*;

const MAC: usize = 0xfd58_0000;
const N: usize = 16;
const SLOT: usize = 2048;
#[repr(C, align(4096))]
struct Pool([u8; 2 * N * SLOT]);
static mut BUFFERS: Pool = Pool([0; 2 * N * SLOT]);
static STARTED: A = A::new(0);
fn cache(pa: usize, rx: bool) {
    unsafe {
        for a in (pa..pa + SLOT).step_by(64) {
            if rx {
                asm!("dc ivac, {}",in(reg)a,options(nostack))
            } else {
                asm!("dc civac, {}",in(reg)a,options(nostack))
            }
        }
        asm!("dsb sy", options(nostack))
    }
}
fn w(off: usize, x: u32) {
    write(MAC + off, x)
}
fn r(off: usize) -> u32 {
    read(MAC + off)
}
pub(super) fn stop() {
    w(0x210, !0);
    w(0x808, 0);
    w(0x3044, 0);
    w(0x5044, 0);
}
fn init(pool: usize) -> Result<u64, u64> {
    if (r(0) >> 24) & 15 != 6 {
        return Err(3);
    }
    // No recycle after fault without a confirmed hardware reset.
    STARTED
        .compare_exchange(0, 1, AcqRel, Acquire)
        .map_err(|_| 2u64)?;
    stop();
    for tx in 0..2 {
        let d = 0x2000 + tx * 0x2000;
        let q = d + 0x1000;
        for j in 0..N {
            let pa = pool + (tx * N + j) * SLOT;
            cache(pa, false);
            w(d + j * 12 + 4, pa as u32);
            w(d + j * 12 + 8, 0);
            w(d + j * 12, if tx == 0 { 0x08008000 } else { 0 })
        }
        w(q + 0x4c, 8);
        for off in [0, 4, 8, 12, 0x14, 0x18, 0x20, 0x2c, 0x30] {
            w(q + off, 0)
        }
        w(q + 0x1c, (3 * N - 1) as u32);
        w(q + 0x10, ((N as u32) << 16) | SLOT as u32);
        w(q + 0x24, 1);
        w(q + 0x28, if tx == 0 { 0x00050001 } else { 0 });
        w(q + 0x40, 1 << 16);
    }
    w(0x208, !0);
    w(0x214, 0x12000);
    w(0x3044, 0x20001);
    w(0x5044, 0x20001);
    Ok(0)
}
pub(super) fn call(i: usize, a: u64, b: u64, c: u64) -> Result<u64, u64> {
    let base = (&raw mut BUFFERS) as usize;

    let mut buf = [0u8; 1514];
    match (a, b) {
        (0, 0 | 0x8c | 0x200 | 0xe14 | 0x3008 | 0x5008 | 0x808 | 0x300) => {
            return Ok(r(b as usize) as u64);
        }
        (1, 0xe14) if c & !0x1f0000 == 0 => w(0xe14, 0x28200000 | c as u32),
        (1, 0x208) if c == 0x12000 => w(0x208, 0x12000),
        (1, 4 | 8 | 12 | 0x8c | 0x300 | 0x3b4 | 0x808 | 0x80c | 0x810 | 0x814 | 0xb34 | 0xd80)
            if c <= u32::MAX as u64 =>
        {
            w(b as usize, c as u32)
        }
        (2, 0) => return init(base),
        (3, 0) if STARTED.load(Acquire) != 0 => lines::arm(Device::Genet),
        (4, _) if STARTED.load(Acquire) != 0 => {
            let n = r(0x300c) & 65535;
            if r(0x3008) & 65535 == n {
                return Ok(0);
            }
            let j = n as usize % N;
            let status = r(0x2000 + 12 * j);
            let size = ((status >> 16) & 4095) as usize;
            let valid = status & 0x601f == 0x6000 && (16..=1516).contains(&size);
            let pa = base + j * SLOT;
            cache(pa, true);
            if valid {
                unsafe {
                    ptr::copy_nonoverlapping((pa + 2) as *const u8, buf.as_mut_ptr(), size - 2)
                }
            }
            w(0x2000 + 12 * j, 0x08008000);
            w(0x300c, (n + 1) & 65535);
            if !valid {
                return Ok(1);
            }
            el0::frame_io(group(i), b, &mut buf[..size - 2], true).ok_or(3u64)?;
            return Ok((size - 2) as u64);
        }
        (5, _) if STARTED.load(Acquire) != 0 && (60..=1514).contains(&c) => {
            let n = r(0x500c) & 65535;
            let used = n.wrapping_sub(r(0x5008)) & 65535;
            if used >= N as u32 - 1 {
                return Err(2);
            }
            let j = n as usize % N;
            let pa = base + (N + j) * SLOT;
            el0::frame_io(group(i), b, &mut buf[..c as usize], false).ok_or(3u64)?;
            unsafe { ptr::copy_nonoverlapping(buf.as_ptr(), pa as *mut u8, c as usize) }
            cache(pa, false);
            w(0x4000 + j * 12, ((c as u32) << 16) | 0x7fc0);
            w(0x500c, (n + 1) & 65535);
            return Ok(((n + 1) & 65535) as u64);
        }
        _ => return Err(8),
    }
    Ok(0)
}
