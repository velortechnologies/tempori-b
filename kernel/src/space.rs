//! Only private image/stack pages live in the first 2 MiB. Heap ownership
//! stays with the job allocator (second L3). Never fall back to an identity VA.
use core::{arch::asm, ptr};
use kernel::bsp::aspace;
const PAGE: usize = 4096;
const BASE: u64 = aspace::USER_GIB4_BASE;
pub(super) const SP: u64 = kernel::STACK_TOP - 512;

#[derive(Clone, Copy)]
pub(super) struct Slot {
    pub root: u64,
}

pub(super) struct Space(pub Slot);
impl Drop for Space {
    fn drop(&mut self) {
        // Either unpublished, or switched away and invalidated by the owner.
        unsafe {
            for k in 0..512 {
                if let Some(pa) = aspace::private_frame(self.0.root, k, false) {
                    crate::ram::give(pa, 1);
                }
            }
            crate::ram::give(self.0.root as usize, 4);
        }
    }
}

impl Space {
    pub fn load(
        image: &[u8],
        args: &[u8; 256],
        env: &[u8; 256],
        minimum: usize,
    ) -> Result<(Self, u64), i64> {
        let program = kernel::program_for_stack(image, minimum).map_err(|_| -8i64)?;
        let root = crate::ram::take(4).ok_or(-12i64)? as u64;
        unsafe {
            (root as *mut u8).write_bytes(0, 4 * PAGE);
            aspace::new_root(root);
        }
        let space = Self(Slot { root });
        let page = |index, flags| {
            let pa = crate::ram::take(1).ok_or(-12i64)?;
            unsafe {
                (pa as *mut u8).write_bytes(0, PAGE);
                aspace::map_private(root, index, pa as u64, flags);
            }
            Ok::<_, i64>(pa)
        };
        let ctr: u64;
        unsafe {
            asm!("mrs {}, ctr_el0",out(reg)ctr);
        }
        let line = 4usize << ((ctr >> 16) & 15);
        for seg in program.loads() {
            let start = (seg.va - BASE) as usize;
            let file_end = start + seg.bytes.len();
            for k in start / PAGE..(start + seg.mem as usize).div_ceil(PAGE) {
                let pa = page(k, seg.flags)?;
                let lo = start.max(k * PAGE);
                let hi = file_end.min((k + 1) * PAGE);
                if hi > lo {
                    unsafe {
                        ptr::copy_nonoverlapping(
                            seg.bytes.as_ptr().add(lo - start),
                            (pa + lo % PAGE) as *mut u8,
                            hi - lo,
                        )
                    }
                }
                if seg.flags == 5 {
                    for off in (0..PAGE).step_by(line) {
                        unsafe { asm!("dc cvau, {}",in(reg) (pa+off),options(nostack)) }
                    }
                }
            }
        }
        for k in (512 - program.stack_pages)..512 {
            page(k, 6)?;
        }
        space
            .0
            .transfer(SP, args.as_ptr().cast_mut(), 256, true)
            .unwrap();
        space
            .0
            .transfer(SP + 256, env.as_ptr().cast_mut(), 256, true)
            .unwrap();
        unsafe { asm!("dsb ish", "ic ialluis", "dsb ish", "isb", options(nostack)) }
        Ok((space, program.entry))
    }
}
impl Slot {
    // All callers pass valid kernel buffers of at most 256 bytes. Validate
    // both leaves before copying even the first byte. No heap aliases.
    pub(super) fn transfer(self, addr: u64, buf: *mut u8, len: usize, write: bool) -> Option<()> {
        if len > 256 {
            return None;
        }
        unsafe { self.copy_private(addr, buf, len, write) }
    }
    // SAFETY: buf covers len bytes of private kernel memory for the direction.
    // Validate both private pages before copying; never walk more than two.
    pub(super) unsafe fn copy_private(
        self,
        addr: u64,
        buf: *mut u8,
        len: usize,
        write: bool,
    ) -> Option<()> {
        if len > PAGE
            || addr < BASE
            || addr >= kernel::STACK_TOP
            || addr.checked_add(len as u64)? > kernel::STACK_TOP
        {
            return None;
        }
        let a = (addr - BASE) as usize;
        let n = len.min(PAGE - a % PAGE);
        unsafe {
            let first = aspace::private_frame(self.root, a / PAGE, write)? + a % PAGE;
            let second = if len > n {
                aspace::private_frame(self.root, a / PAGE + 1, write)?
            } else {
                0
            };
            for (pa, off, count) in [(first, 0, n), (second, n, len - n)] {
                if count == 0 {
                    continue;
                }
                if write {
                    ptr::copy_nonoverlapping(buf.add(off), pa as *mut u8, count)
                } else {
                    ptr::copy_nonoverlapping(pa as *const u8, buf.add(off), count)
                }
            }
        }
        Some(())
    }
}
