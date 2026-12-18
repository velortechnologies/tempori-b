//! Pi 4 header. Mediate shared GPIO words; neither owner gets a whole MMIO page.
use super::*;
mod genet;
mod sdio;
pub(crate) static ENABLE: A = A::new(0);
static OWN: [A; 4] = [const { A::new(NONE) }; 4];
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
        #[cfg(board = "rpi4")]
        if k < 3 {
            lines::disarm(k)
        }
        if k == 3 {
            sdio::stop()
        } else if k == 2 {
            genet::stop()
        } else if k == 0 {
            edge(0);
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
    if op == super::sysno::HEADER_GRANT {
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
            || b > 3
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
    if op == super::sysno::HEADER_SDIO {
        if OWN[3].load(Acquire) != DIR[i].pid.load(Acquire) {
            return Err(8);
        }
        return sdio::call(a, b, c);
    }
    if op == super::sysno::HEADER_GENET {
        if OWN[2].load(Acquire) != DIR[i].pid.load(Acquire) {
            return Err(8);
        }
        return genet::call(i, a, b, c);
    }
    if OWN[(op - super::sysno::HEADER_GPIO) as usize].load(Acquire) != DIR[i].pid.load(Acquire) {
        return Err(8);
    }
    if op == super::sysno::HEADER_GPIO {
        if !matches!(a, 17 | 22 | 27) {
            return Err(8);
        }
        let p = a as usize;
        match b {
            #[cfg(board = "rpi4")]
            3 if p == 27 && c <= 3 => {
                lines::disarm(0);
                edge(c);
                if c != 0 {
                    lines::arm(0)
                }
            }
            4 if p == 27 => return Ok((read(GPIO + 0x40) & EDGE != 0) as u64),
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
        // BSC1 register window, only DONE/TX interrupts, no DMA.
        match (a, b) {
            #[cfg(board = "rpi4")]
            (0, 0x104) => lines::arm(1),
            #[cfg(board = "rpi4")]
            (0, 0x108) => lines::disarm(1),
            (0, 0x10c) => return Ok(((read(GPIO + 0x34) >> 2) & 3) as u64),
            (1, 0x110) if c < 4 => {
                // Open drain: release to external pullups, never drive a high.
                write(GPIO + 0x28, 12);
                mode(2, (c & 1) as u32);
                mode(3, ((c >> 1) & 1) as u32);
            }
            (0, 0x100) => {
                mode(2, 4);
                mode(3, 4)
            }
            (0, 4 | 0x10) => return Ok(read(BSC + b as usize) as u64),
            (1, 0) if c & !0x83b1 == 0 => write(BSC, c as u32),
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

#[cfg(board = "rpi4")]
pub(crate) mod lines {
    use super::*;
    const D: usize = 0xff841000;
    const IDS: [usize; 3] = [145, 149, 189];
    static READY: [A; 3] = [const { A::new(0) }; 3];
    fn bit(k: usize, reg: usize) {
        let id = IDS[k];
        write(D + reg + 4 * (id / 32), 1 << (id % 32))
    }
    pub(super) fn disarm(k: usize) {
        bit(k, 0x180);
        READY[k].store(0, Release);
    }
    pub(super) fn arm(k: usize) {
        let id = IDS[k];
        disarm(k);
        unsafe {
            ((D + 0x800 + id) as *mut u8).write_volatile(1 << sched::cpu_id());
            ((D + 0x400 + id) as *mut u8).write_volatile(0xa0);
            asm!("dsb sy", options(nostack));
        }
        bit(k, 0x280);
        bit(k, 0x100);
    }
    pub(crate) fn interrupt(id: u32) -> bool {
        let Some(k) = IDS.iter().position(|&n| n == id as usize) else {
            return false;
        };
        bit(k, 0x180);
        READY[k].store(1, Release);
        true
    }
    pub(crate) fn allowed(i: usize, line: u64) -> bool {
        matches!(line, 3..=5)
            && leader(i)
            && OWN[line as usize - 3].load(Acquire) == DIR[i].pid.load(Acquire)
    }
    pub(crate) fn ready(i: usize, line: u64) -> bool {
        allowed(i, line) && READY[line as usize - 3].load(Acquire) != 0
    }
}
const EDGE: u32 = 1 << 27;
fn edge(v: u64) {
    field(GPIO + 0x4c, EDGE, 0);
    field(GPIO + 0x58, EDGE, 0);
    write(GPIO + 0x40, EDGE);
    if v & 1 != 0 {
        field(GPIO + 0x4c, EDGE, EDGE)
    }
    if v & 2 != 0 {
        field(GPIO + 0x58, EDGE, EDGE)
    }
}
