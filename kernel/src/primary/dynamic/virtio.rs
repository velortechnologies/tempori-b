//! Narrow DMA broker for virtio-mmio slot 0. No packet knowledge here.
//! Descriptor addresses/flags and Queue* addresses are never writable by EL0.
//! Only the granted leader can configure the device. IRQ never takes a lock.
use super::*;
use kernel::{
    bsp::gic::virtio0 as spi,
    driver_policy::{self as policy, DEPTH, PAGE, VIRTIO},
};
pub(crate) static TEST: A = A::new(0);
static CPU: A = A::new(NONE);
static EVENT: A = A::new(0);
static DATA: A = A::new(0);
static RINGS: A = A::new(0);
static DESC: A = A::new(0);
static POOL_PA: A = A::new(0);
static VQ_PA: A = A::new(0);
static POISON: A = A::new(0);
const MMIO: usize = 0xa000000;
fn reg(off: usize) -> *mut u32 {
    (MMIO + off) as *mut u32
}
fn read(off: usize) -> u32 {
    unsafe {
        let x = reg(off).read_volatile();
        asm!("dmb oshld", options(nostack));
        x
    }
}
fn write(off: usize, v: u32) {
    unsafe {
        asm!("dmb oshst", options(nostack));
        reg(off).write_volatile(v);
        asm!("dsb sy", options(nostack))
    }
}
pub(super) fn pinned(handle: u64) -> bool {
    handle != 0 && (DATA.load(Acquire) == handle || private_ring(handle))
}
pub(super) fn private_ring(handle: u64) -> bool {
    handle != 0 && RINGS.load(Acquire) == handle
}
pub(super) fn quarantined(pa: usize) -> bool {
    POISON.load(Acquire) != 0
        && (pa as u64 == POOL_PA.load(Acquire) || pa as u64 == VQ_PA.load(Acquire))
}
pub(crate) fn interrupt() {
    if CPU.load(Acquire) == sched::cpu_id() as u64 {
        EVENT.store(1, Release)
    }
}
pub(super) fn pending() -> bool {
    EVENT.load(Acquire) != 0
}
fn reset() -> bool {
    write(0x70, 0);
    for _ in 0..4096 {
        if read(0x70) == 0 {
            return true;
        }
        core::hint::spin_loop()
    }
    false
}
pub(super) fn cleanup(i: usize) {
    let pid = DIR[i].pid.load(Acquire);
    if driver::device(pid) != Some(VIRTIO) || CPU.load(Acquire) == NONE {
        return;
    }
    spi::mask();
    CPU.store(NONE, Release);
    if !reset() {
        POISON.store(1, Release);
        return;
    }
    unsafe { asm!("dsb sy", options(nostack)) }
    let desc = DESC.swap(0, AcqRel);
    if desc != 0 {
        unsafe { ram::give(desc as usize, 1) }
    }
    DATA.store(0, Release);
    RINGS.store(0, Release);
    EVENT.store(0, Release);
}
fn bind(pid: u64, data: u64, rings: u64) -> Result<u64, u64> {
    if POISON.load(Acquire) != 0 || CPU.load(Acquire) != NONE {
        return Err(2);
    }
    if read(0) != 0x74726976 || read(4) != 2 || read(8) != 1 {
        return Err(5);
    }
    let (pool, vq) = {
        let mut g = transaction();
        (
            shm::dma_owner(&mut g, pid, data, 9, false)?,
            shm::dma_owner(&mut g, pid, rings, 2, true)?,
        )
    };
    if !reset() {
        return Err(5);
    }
    let desc = ram::take(1).ok_or(12u64)?;
    unsafe { (desc as *mut u8).write_bytes(0, PAGE) }
    POOL_PA.store(pool as u64, Release);
    VQ_PA.store(vq as u64, Release);
    DESC.store(desc as u64, Release);
    DATA.store(data, Release);
    RINGS.store(rings, Release);
    EVENT.store(0, Release);
    CPU.store(sched::cpu_id() as u64, Release);
    spi::route(sched::cpu_id());
    Ok(spi::IRQ as u64)
}
fn setup(q: u64) -> Result<u64, u64> {
    if q > 1 || read(0x70) != 11 {
        return Err(3);
    }
    write(0x30, q as u32);
    if read(0x44) != 0 || read(0x34) < DEPTH as u32 {
        return Err(2);
    }
    let vq = VQ_PA.load(Acquire) + q * PAGE as u64;
    let desc = DESC.load(Acquire) + q * DEPTH as u64 * 16;
    write(0x38, DEPTH as u32);
    for (off, pa) in [(0x80, desc), (0x90, vq), (0xa0, vq + 2048)] {
        write(off, pa as u32);
        write(off + 4, (pa >> 32) as u32);
    }
    write(0x44, 1);
    Ok(0)
}
fn descriptor(q: u64, id: u64, len: u64) -> Result<u64, u64> {
    let offset = policy::dma_slot(q, id, len)?;
    let pa = POOL_PA.load(Acquire) + offset as u64;
    let addr = DESC.load(Acquire) + (q * DEPTH as u64 + id) * 16;
    unsafe {
        (addr as *mut u64).write_volatile(pa);
        ((addr + 8) as *mut u32).write_volatile(len as u32);
        ((addr + 12) as *mut u32).write_volatile(if q == 0 { 2 } else { 0 });
        asm!("dmb oshst", options(nostack))
    }
    Ok(0)
}
#[deny(unreachable_patterns)]
pub(super) fn call(i: usize, op: u64, a: u64, b: u64, c: u64) -> Result<u64, u64> {
    let pid = DIR[i].pid.load(Acquire);
    if !leader(i) || driver::device(pid) != Some(VIRTIO) {
        return Err(8);
    }
    if op == super::sysno::VIRTIO_BIND {
        return bind(pid, a, b);
    }
    if CPU.load(Acquire) != sched::cpu_id() as u64 {
        return Err(8);
    }
    match op {
        super::sysno::VIRTIO_READ
            if matches!(
                a,
                0 | 4 | 8 | 12 | 0x10 | 0x60 | 0x70 | 0xfc | 0x100 | 0x104
            ) =>
        {
            Ok(read(a as usize) as u64)
        }
        super::sysno::VIRTIO_WRITE => {
            match a {
                0x14 | 0x24 | 0x50 if b <= 1 => (),
                // Only VERSION_1 (high word) and MAC (low word). Never
                // negotiate indirect descriptors, packed rings or offloads.
                0x20 if b == 1 || b == 32 => {
                    write(0x24, if b == 1 { 1 } else { 0 });
                }
                0x64 if (1..=3).contains(&b) => (),
                0x70 if matches!((read(0x70), b), (0, 1) | (1, 3) | (3, 11) | (11, 15)) => (),
                _ => return Err(8),
            }
            write(a as usize, b as u32);
            Ok(0)
        }
        super::sysno::VIRTIO_QUEUE => setup(a),
        super::sysno::VIRTIO_DESCRIPTOR => descriptor(a, b, c),
        super::sysno::VIRTIO_WAIT => {
            wait(i, Block::Virtio, a)?;
            Ok(EVENT.swap(0, AcqRel))
        }
        super::sysno::VIRTIO_RESET => {
            cleanup(i);
            if POISON.load(Acquire) != 0 {
                Err(5)
            } else {
                Ok(0)
            }
        }
        _ => Err(8),
    }
}
