//! Pi 4 header. Mediate shared GPIO words; neither owner gets a whole MMIO page.
use super::*;
pub(crate) static ENABLE: A = A::new(0);
static OWN: [A; 2] = [const { A::new(NONE) }; 2];
const GPIO: usize = 0xfe20_0000;
const BSC: usize = 0xfe80_4000;
fn read(a: usize) -> u32 {
    unsafe {
        let v = (a as *const u32).read_volatile();
        asm!("dmb sy", options(nostack));
        v
    }
}
fn write(a: usize, v: u32) {
    unsafe {
        (a as *mut u32).write_volatile(v);
        asm!("dsb sy", options(nostack));
    }
}
fn field(a: usize, mask: u32, v: u32) {
    write(a, (read(a) & !mask) | (v & mask))
}
fn mode(p: usize, v: u32) {
    let s = 3 * (p % 10);
    field(GPIO + 4 * (p / 10), 7 << s, v << s)
}
fn pull(p: usize, v: u32) {
    let s = 2 * (p % 16);
    field(GPIO + 0xe4 + 4 * (p / 16), 3 << s, v << s)
}
pub(super) fn cleanup(i: usize) {
    let pid = DIR[i].pid.load(Acquire);
    if pid == NONE {
        return;
    }
    for (k, o) in OWN.iter().enumerate() {
        if o.load(Acquire) != pid {
            continue;
        }
        if k == 0 {
            for p in [17, 27] {
                mode(p, 0);
                pull(p, 2)
            }
        } else {
            write(BSC, 0x30);
            write(BSC + 4, 0x302);
            mode(2, 0);
            mode(3, 0)
        }
        o.store(NONE, Release);
    }
}
pub(super) fn call(i: usize, op: u64, a: u64, b: u64, c: u64) -> Result<u64, u64> {
    if ENABLE.load(Acquire) == 0 || !leader(i) {
        return Err(8);
    }
    if op == 126 {
        if i != 0 {
            return Err(8);
        }
        let _guard = transaction();
        let j = index(a);
        if j == 0
            || !live(a)
            || !leader(j)
            || stopping(j)
            || shm::closed(a)
            || DIR[j].held.load(Acquire) == 0
            || b > 1
        {
            return Err(3);
        }
        if OWN.iter().any(|o| o.load(Acquire) == a) {
            return Err(2);
        }
        OWN[b as usize]
            .compare_exchange(NONE, a, AcqRel, Acquire)
            .map_err(|_| 2u64)?;
        return Ok(0);
    }
    if OWN[(op - 127) as usize].load(Acquire) != DIR[i].pid.load(Acquire) {
        return Err(8);
    }
    if op == 127 {
        if !matches!(a, 17 | 22 | 27) {
            return Err(8);
        }
        let p = a as usize;
        match b {
            0 => return Ok(((read(GPIO + 0x34) >> p) & 1) as u64),
            1 if c <= 2 => {
                mode(p, 0);
                pull(p, c as u32)
            }
            2 if p == 17 && c <= 1 => {
                mode(27, 0);
                write(GPIO + if c == 1 { 0x1c } else { 0x28 }, 1 << p);
                mode(p, 1)
            }
            _ => return Err(8),
        }
    } else {
        // BSC1 register window, interrupt enables and DMA inaccessible.
        match (a, b) {
            (0, 0x100) => {
                mode(2, 4);
                mode(3, 4)
            }
            (0, 4 | 0x10) => return Ok(read(BSC + b as usize) as u64),
            (1, 0) if c & !0x80b1 == 0 => write(BSC, c as u32),
            (1, 4) if c & !0x302 == 0 => write(BSC + 4, c as u32),
            (1, 8) if (1..=16).contains(&c) => write(BSC + 8, c as u32),
            (1, 12) if (8..=119).contains(&c) => write(BSC + 12, c as u32),
            (1, 16) if c < 256 => write(BSC + 16, c as u32),
            (1, 20) if (626..=65534).contains(&c) && c % 2 == 0 => write(BSC + 20, c as u32),
            _ => return Err(8),
        }
    }
    Ok(0)
}
