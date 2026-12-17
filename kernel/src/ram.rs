//! virt only. Boot publishes the bitmap before any secondary starts.
use core::{
    arch::asm,
    cell::UnsafeCell,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::*},
};
use kernel::phys::{BASE, PAGE, Pages};
struct Shared(UnsafeCell<Pages>);
// SAFETY: all access is serialized by LOCK, with local interrupts masked.
unsafe impl Sync for Shared {}
static MAP: Shared = Shared(UnsafeCell::new(Pages::new()));
static LOCK: AtomicBool = AtomicBool::new(false);
static LOW: AtomicUsize = AtomicUsize::new(0);
static BOOT_NS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
pub fn uptime_ns() -> u64 {
    crate::time::monotonic_ns().saturating_sub(BOOT_NS.load(Acquire))
}
static INITIAL: AtomicUsize = AtomicUsize::new(0);
fn with<T>(f: impl FnOnce(&mut Pages) -> T) -> T {
    let saved: u64;
    unsafe {
        asm!("mrs {},daif","msr daifset,#0xf",out(reg)saved,options(nostack));
    }
    while LOCK
        .compare_exchange_weak(false, true, Acquire, Relaxed)
        .is_err()
    {
        core::hint::spin_loop()
    }
    let result = f(unsafe { &mut *MAP.0.get() });
    LOCK.store(false, Release);
    unsafe {
        asm!("msr daif, {}",in(reg)saved,options(nostack));
    }
    result
}
pub unsafe fn init(dtb: *const u8) {
    BOOT_NS.store(crate::time::monotonic_ns(), Release);
    unsafe extern "C" {
        static __stack_top: u8;
    }
    let blob = unsafe { kernel::dtb_as_slice(dtb) }.expect("virt DTB");
    let info = kernel::virt_ram(blob).expect("unsupported virt memory map");
    #[cfg(board = "rpi4")]
    let info = {
        let mut m = info;
        m.bytes = m.bytes.min(128 << 20);
        m
    };
    let top = core::ptr::addr_of!(__stack_top) as usize;
    let end = BASE + info.bytes as usize;
    assert!(
        top < end && blob.as_ptr() as usize >= BASE && blob.as_ptr() as usize + blob.len() <= end
    );
    unsafe { kernel::hal::mmu::configure_ram(info.bytes) };
    let total = with(|p| {
        p.init(info.bytes as usize);
        p.reserve(BASE as u64, top as u64);
        p.reserve(
            blob.as_ptr() as u64,
            blob.as_ptr() as u64 + blob.len() as u64,
        );
        for (a, b) in info.reserved {
            p.reserve(a, b)
        }
        p.reserve(
            kernel::phys::BASE as u64 + 0xa00000,
            kernel::phys::BASE as u64 + 0xa02000,
        );
        p.reserve(
            kernel::phys::BASE as u64 + 0xc00000,
            kernel::phys::BASE as u64 + 0xc01000,
        );
        p.available()
    });
    INITIAL.store(total, Release);
    LOW.store(top, Release);
}

/// QEMU `raspi3ap` `-kernel` has no FDT in `x0` — fixed 512 MiB bank from PA 0.
#[cfg(board = "rpi_zero2w")]
pub unsafe fn init_fixed(bytes: u64) {
    BOOT_NS.store(crate::time::monotonic_ns(), Release);
    unsafe extern "C" {
        static __stack_top: u8;
    }
    let top = core::ptr::addr_of!(__stack_top) as usize;
    assert!(bytes >= kernel::bsp::RAM_IDENTITY_SIZE && bytes <= kernel::bsp::GUEST_RAM_BYTES);
    assert!(top < BASE + bytes as usize);
    unsafe { kernel::hal::mmu::configure_ram(bytes) };
    let initrd = kernel::bsp::ZERO_INITRD_LOAD;
    let initrd_end = initrd + kernel::bsp::ZERO_INITRD_MAX;
    let total = with(|p| {
        p.init(bytes as usize);
        p.reserve(BASE as u64, top as u64);
        p.reserve(initrd, initrd_end);
        p.reserve(
            kernel::phys::BASE as u64 + 0xa00000,
            kernel::phys::BASE as u64 + 0xa02000,
        );
        p.reserve(
            kernel::phys::BASE as u64 + 0xc00000,
            kernel::phys::BASE as u64 + 0xc01000,
        );
        p.available()
    });
    INITIAL.store(total, Release);
    LOW.store(top, Release);
}
pub fn owns(addr: usize) -> bool {
    let low = LOW.load(Acquire);
    low != 0 && addr >= low && addr < BASE + kernel::hal::ram_bytes() as usize
}
pub fn take(n: usize) -> Option<usize> {
    with(|p| p.take(n))
}
pub unsafe fn give(pa: usize, n: usize) {
    with(|p| p.give(pa, n))
}
pub fn free() -> usize {
    with(|p| p.available())
}
pub fn initial() -> usize {
    INITIAL.load(Acquire)
}
pub fn report() {
    use kernel::hal::uart;
    uart::puts("mm: MiB=");
    uart::put_u64_decimal(kernel::hal::ram_bytes() >> 20);
    uart::puts(" free_pages=");
    uart::put_u64_decimal(initial() as u64);
    uart::puts("\n");
}
pub fn probe() {
    use kernel::hal::uart;
    let start = free();
    assert!(take(start + 1).is_none());
    let addr = take(1).expect("no available RAM");
    unsafe {
        let p = addr as *mut u64;
        p.write_volatile(0xaabbccddee);
        assert_eq!(p.read_volatile(), 0xaabbccddee);
        p.write_volatile(0);
        give(addr, 1);
    }
    assert_eq!(free(), start);
    uart::puts("mm: high page=");
    uart::put_u64_decimal((addr / PAGE) as u64);
    uart::puts("\n");
}
