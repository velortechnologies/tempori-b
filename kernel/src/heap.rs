//! Kernel heap. SMP affinity is fixed; frees need not run on the allocating PE.
use core::alloc::{GlobalAlloc, Layout};
use kernel::memory::Memory;
pub static RAM: Memory = Memory::new();
struct KernelHeap;
#[global_allocator]
static HEAP: KernelHeap = KernelHeap;
// SAFETY: sched::bind runs before heap users. Arena ownership is atomic;
// no logging, recursive allocation or locks in either operation.
unsafe impl GlobalAlloc for KernelHeap {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        #[cfg(any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"))]
        if l.size() > 1024 {
            if l.align() > 4096 {
                return core::ptr::null_mut();
            }
            return crate::ram::take(l.size().div_ceil(4096)).unwrap_or(0) as *mut u8;
        }
        let p = RAM.alloc(crate::sched::cpu_id(), l);
        #[cfg(any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"))]
        if p.is_null() && l.align() <= 4096 {
            return crate::ram::take(1).unwrap_or(0) as *mut u8;
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        #[cfg(any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"))]
        if crate::ram::owns(p as usize) {
            unsafe { crate::ram::give(p as usize, l.size().div_ceil(4096)) };
            return;
        }
        unsafe { RAM.free(p, l) }
    }
}
#[cfg(all(
    any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
    feature = "smp"
))]
pub fn smoke() {
    use alloc::{boxed::Box, vec::Vec};
    let cpu = crate::sched::cpu_id();
    let mut v = Vec::<u64>::new();
    v.try_reserve_exact(1024).unwrap();
    let b = Box::new(core::hint::black_box(123u64));
    for n in 0..1024 {
        v.push(n + *b);
    }
    assert_eq!(core::hint::black_box(&v)[1023], 1146);
    assert!(v.try_reserve_exact(usize::MAX).is_err());
    let mut rt = RAM
        .rt_slot(cpu, crate::sched::ipc_current_task().raw() as usize)
        .unwrap();
    rt.bytes()[0] = 123;
    assert_eq!(core::hint::black_box(rt.bytes())[0], 123);
}
