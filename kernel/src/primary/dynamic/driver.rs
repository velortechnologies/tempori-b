//! One non-transferable controller lease per pinned process. Only the leader
//! can issue calls; workers share the VA. No long operation under transaction.
use super::*;
use kernel::{
    bsp::{aspace, gic::uart1},
    driver_policy::{self as policy, FW, PAGE, UART},
};
pub(crate) static ENABLE: A = A::new(0);
static OWNERS: [A; 4] = [const { A::new(NONE) }; 4];
static UART_CPU: A = A::new(NONE);
static PENDING: A = A::new(0);
static SERIAL: A = A::new(0);
static POISON: A = A::new(0);
#[derive(Clone, Copy)]
struct Map {
    root: u64,
    l3: usize,
    pa: usize,
    pages: usize,
}
static mut MAPS: [Option<Map>; N] = [None; N];

pub(super) fn device(pid: u64) -> Option<u64> {
    OWNERS
        .iter()
        .position(|o| o.load(Acquire) == pid)
        .map(|k| k as u64 + 1)
}
fn grant(i: usize, pid: u64, dev: u64) -> Result<u64, u64> {
    if i != 0 {
        return Err(8);
    }
    if (dev == policy::VIRTIO) != (ENABLE.load(Acquire) == 2) {
        return Err(8);
    }
    let _g = transaction();
    let j = index(pid);
    if !live(pid) || !leader(j) || shm::closed(pid) || stopping(j) {
        return Err(3);
    }
    policy::grant(
        i,
        pid,
        DIR[j].held.load(Acquire) != 0,
        dev,
        device(pid).is_some(),
    )?;
    if dev == FW && POISON.load(Acquire) != 0 {
        return Err(2);
    }
    OWNERS[(dev - 1) as usize]
        .compare_exchange(NONE, pid, AcqRel, Acquire)
        .map_err(|_| 2u64)?;
    Ok(0)
}
// Called only on the owning PE with interrupts masked. Device IRQ holds
// no transaction lock and cannot race another PE through a remote TCB.
pub(crate) fn interrupt() {
    if UART_CPU.load(Acquire) != sched::cpu_id() as u64 {
        return;
    }
    uart1::mask();
    if let Some(seq) = SERIAL.load(Relaxed).checked_add(1) {
        SERIAL.store(seq, Relaxed);
        PENDING.store(seq, Release);
    }
}
pub(super) fn ready() -> bool {
    PENDING.load(Acquire) != 0
}
fn reset_uart() {
    uart1::mask();
    unsafe {
        let base = 0x0904_0000usize as *mut u32;
        base.add(0x38 / 4).write_volatile(0);
        base.add(0x30 / 4).write_volatile(0);
        base.add(0x48 / 4).write_volatile(0);
        for _ in 0..32 {
            if base.add(0x18 / 4).read_volatile() & 16 != 0 {
                break;
            }
            let _ = base.read_volatile();
        }
        base.add(0x44 / 4).write_volatile(0x7ff);
        asm!("dsb sy", options(nostack));
    }
    uart1::clear();
    PENDING.store(0, Release);
}
fn map(i: usize, dev: u64, pages: u64) -> Result<u64, u64> {
    if dev == FW && !(1..=64).contains(&pages) {
        return Err(3);
    }
    if unsafe { MAPS[i].is_some() } {
        return Err(2);
    }
    // FW: kernel-only descriptor immediately follows the page-table frame.
    let extra = if dev == UART { 1 } else { 2 };
    let n = pages as usize;
    let l3 = ram::take(extra + n).ok_or(12u64)?;
    let pa = l3 + extra * PAGE;
    let root = unsafe { (*tcb(i)).root & 0xffff_ffff };
    if dev == UART {
        reset_uart();
        uart1::route(sched::cpu_id());
        UART_CPU.store(sched::cpu_id() as u64, Release);
    } else {
        unsafe { ((l3 + PAGE) as *mut u8).write_bytes(0, (n + 1) * PAGE) }
    }
    let _g = transaction();
    let va = unsafe {
        MAPS[i] = Some(Map {
            root,
            l3,
            pa,
            pages: n,
        });
        aspace::driver_install(root, l3, (dev == FW).then_some((pa, n)))
    };
    Ok(va)
}
fn release(i: usize, dev: u64) -> Result<u64, u64> {
    let m = unsafe { ptr::addr_of_mut!(MAPS[i]).replace(None) }.ok_or(3u64)?;
    if dev == UART {
        reset_uart();
        UART_CPU.store(NONE, Release);
    }
    unsafe {
        {
            let _g = transaction();
            aspace::driver_remove(m.root, i + 1);
        }
        // Unknown DMA completion: quarantine descriptor AND frames until reboot.
        if dev == UART {
            ram::give(m.l3, 1)
        } else if POISON.load(Acquire) == 0 {
            ram::give(m.l3, m.pages + 2)
        }
    }
    Ok(0)
}
pub(super) fn cleanup(i: usize) {
    let pid = DIR[i].pid.load(Acquire);
    if let Some(dev) = device(pid) {
        let _ = release(i, dev);
        OWNERS[(dev - 1) as usize].store(NONE, Release);
    }
}
// QEMU virt coherent fw_cfg DMA. Only read selector 0 (signature). Never
// accept a descriptor, physical address, or firmware selector from EL0.
fn dma(m: Map, offset: u64, len: u64) -> Result<u64, u64> {
    if POISON.load(Acquire) != 0 {
        return Err(2);
    }
    let off = policy::span(m.pages as u64, offset, len)?;
    let desc = m.l3 + PAGE;
    unsafe {
        let d = desc as *mut u32;
        d.write_volatile(10u32.to_be());
        d.add(1).write_volatile((len as u32).to_be());
        d.add(2)
            .cast::<u64>()
            .write_volatile(((m.pa + off) as u64).to_be());
        asm!("dsb sy", options(nostack));
        (0x0902_0010usize as *mut u64).write_volatile((desc as u64).to_be());
        asm!("dsb sy", options(nostack));
        for _ in 0..4096 {
            let status = u32::from_be(d.read_volatile());
            if status <= 1 {
                asm!("dmb oshld", options(nostack));
                return if status == 0 { Ok(len) } else { Err(5) };
            }
            core::hint::spin_loop();
        }
    }
    POISON.store(1, Release);
    Err(6)
}
#[deny(unreachable_patterns)]
pub(super) fn call(i: usize, op: u64, a: u64, b: u64) -> Result<u64, u64> {
    if ENABLE.load(Acquire) == 0 || !leader(i) {
        return Err(8);
    }
    if op == super::sysno::DRIVER_GRANT {
        return grant(i, a, b);
    }
    let dev = device(DIR[i].pid.load(Acquire)).ok_or(8u64)?;
    match (dev, op) {
        (UART, super::sysno::UART_BIND) => return map(i, dev, 0),
        (FW, super::sysno::DMA_ALLOC) => return map(i, dev, a),
        _ => (),
    }
    let m = unsafe { MAPS[i] }.ok_or(8u64)?;
    match (dev, op) {
        (UART, super::sysno::IRQ_UNMASK) if !ready() => {
            uart1::unmask();
            Ok(0)
        }
        (UART, super::sysno::IRQ_UNMASK) => Err(2),
        (UART, super::sysno::IRQ_MASK) => {
            uart1::mask();
            Ok(0)
        }
        (UART, super::sysno::IRQ_WAIT) => {
            wait(i, Block::Irq, a)?;
            Ok(PENDING.load(Acquire))
        }
        (UART, super::sysno::IRQ_ACK) => {
            if a == 0 || PENDING.compare_exchange(a, 0, AcqRel, Acquire).is_err() {
                return Err(3);
            }
            unsafe { asm!("dsb sy", options(nostack)) }
            uart1::clear();
            uart1::unmask();
            Ok(0)
        }
        (FW, super::sysno::DMA_FW_SIGNATURE) => dma(m, a, b),
        (FW, super::sysno::DMA_FREE) => release(i, dev),
        _ => Err(8),
    }
}
pub(crate) fn leases() -> u64 {
    OWNERS.iter().filter(|o| o.load(Acquire) != NONE).count() as u64
}
