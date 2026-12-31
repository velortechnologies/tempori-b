//! Stage 1B — per–address space `TTBR0` roots cloned from the identity kernel L1 (see `docs/stage-1b-aspace.md`).
//! `TTBR1` remains disabled (`mmu-a`); each aspace owns an L1 whose first GiB slots match the audited template; user test
//! mappings live under L1 index 4 (`0x1_0000_0000` window). EL1-only; no raw user load without a prior walk.

use core::ptr::{write_bytes, write_volatile};

use super::mmu::{
    PTE_AP_RO_EL1, PTE_AP_RW_EL1, kernel_l1_slice, pte_l1_table_for_pa, pte_l3_page_el1,
};

/// `va >> 30` for the reserved 1 GiB window used by `mmu-b` smoke (`0x1_0000_0000`).
pub const USER_GIB4_BASE: u64 = 0x1_0000_0000;
const GIB4_L1: usize = 4;

const _: () = assert!((USER_GIB4_BASE >> 30) as usize == GIB4_L1);

/// Inclusive VA range policy: user buffers for `copy_{from,to}_user` must lie in this window.
pub const USER_TEST_BASE: u64 = USER_GIB4_BASE;
pub const USER_TEST_LIMIT: u64 = 0x1_0000_4000;

#[inline]
pub fn far_in_user_test_window(far: u64) -> bool {
    far >= USER_TEST_BASE && far < USER_TEST_LIMIT
}

/// Opaque handle: physical address of the root L1 table (4 KiB) installed in `TTBR0`.
pub struct Aspace {
    root: u64,
}

impl Aspace {
    /// # Safety
    /// Only on QEMU `virt` with [`super::mmu::init_identity_el1`] already executed; `user_phys` must be 4 KiB-aligned RAM.
    pub unsafe fn new_with_user_page(user_va: u64, user_phys: u64, writable: bool) -> Option<Self> {
        if (user_phys & 0xFFF) != 0
            || (user_va & 0xFFF) != 0
            || user_va < USER_TEST_BASE
            || user_va >= USER_TEST_LIMIT
        {
            return None;
        }
        let l1 = unsafe { super::mmu::alloc_pt_page()? } as *mut u64;
        let l2 = unsafe { super::mmu::alloc_pt_page()? } as *mut u64;
        let l3 = unsafe { super::mmu::alloc_pt_page()? } as *mut u64;
        if l1_ix(user_va) as usize != GIB4_L1 {
            return None;
        }
        unsafe {
            let template = kernel_l1_slice();
            let dst = core::slice::from_raw_parts_mut(l1, 512);
            dst.copy_from_slice(&template[..]);
        }
        unsafe {
            write_bytes(l2, 0, 512 * 8);
            write_bytes(l3, 0, 512 * 8);
        }
        let l2i = l2_ix(user_va) as usize;
        let l3i = l3_ix(user_va) as usize;
        let ap = if writable {
            PTE_AP_RW_EL1
        } else {
            PTE_AP_RO_EL1
        };
        let pxn = if writable { 1u64 } else { 0u64 };
        let desc = pte_l3_page_el1(user_phys, ap, pxn);
        unsafe {
            write_volatile(l1.add(GIB4_L1), pte_l1_table_for_pa(l2 as u64));
            write_volatile(l2.add(l2i), pte_l1_table_for_pa(l3 as u64));
            write_volatile(l3.add(l3i), desc);
        }
        Some(Aspace {
            root: (l1 as u64) & !0xFFFu64,
        })
    }

    /// Root to install in `TTBR0` (QEMU `virt` EL1, start level 1).
    #[inline]
    pub fn root_phys(self) -> u64 {
        self.root
    }
}

#[inline]
fn l1_ix(va: u64) -> u32 {
    ((va >> 30) & 0x1ff) as u32
}

#[inline]
fn l2_ix(va: u64) -> u32 {
    ((va as usize) & 0x3FFF_FFFF) as u32 >> 21
}

#[inline]
fn l3_ix(va: u64) -> u32 {
    ((va as usize) & 0x1F_FFFF) as u32 >> 12
}

fn ap_allows_read(ap_bits: u64) -> bool {
    let ap = (ap_bits >> 6) & 0b11;
    matches!(ap, 0b00 | 0b10)
}

fn ap_allows_write(ap_bits: u64) -> bool {
    let ap = (ap_bits >> 6) & 0b11;
    ap == 0b00
}

fn walk_user_leaf(ttbr0_phys: u64, va: u64) -> Option<u64> {
    if va < USER_TEST_BASE || va >= USER_TEST_LIMIT {
        return None;
    }
    let l1 = ttbr0_phys as *const u64;
    let e1 = unsafe { l1.add(l1_ix(va) as usize).read() };
    if (e1 & 0b11) != 0b11 {
        return None;
    }
    let l2p = (e1 & 0xFFFF_F000) as *const u64;
    let e2 = unsafe { l2p.add(l2_ix(va) as usize).read() };
    if (e2 & 0b11) != 0b11 {
        return None;
    }
    let l3p = (e2 & 0xFFFF_F000) as *const u64;
    let e3 = unsafe { l3p.add(l3_ix(va) as usize).read() };
    if (e3 & 0b11) != 0b11 {
        return None;
    }
    Some(e3)
}

/// Validate `[va, va+len)` and copy from user; returns `None` on any unmapped/permission failure (no exception fixup).
pub fn copy_from_user(dst: &mut [u8], ttbr0_phys: u64, user_start: u64) -> Option<()> {
    let end = user_start.checked_add(dst.len() as u64)?;
    if end > USER_TEST_LIMIT {
        return None;
    }
    for (i, b) in dst.iter_mut().enumerate() {
        let va = user_start + (i as u64);
        let leaf = walk_user_leaf(ttbr0_phys, va)?;
        if !ap_allows_read(leaf) {
            return None;
        }
        let pa = (leaf & 0xFFFF_F000) | (va & 0xFFF);
        unsafe {
            *b = (pa as *const u8).read_volatile();
        }
    }
    Some(())
}

/// Validate `[va, va+len)` and copy to user.
pub fn copy_to_user(src: &[u8], ttbr0_phys: u64, user_start: u64) -> Option<()> {
    let end = user_start.checked_add(src.len() as u64)?;
    if end > USER_TEST_LIMIT {
        return None;
    }
    for (i, b) in src.iter().copied().enumerate() {
        let va = user_start + (i as u64);
        let leaf = walk_user_leaf(ttbr0_phys, va)?;
        if !ap_allows_write(leaf) {
            return None;
        }
        let pa = (leaf & 0xFFFF_F000) | (va & 0xFFF);
        unsafe {
            (pa as *mut u8).write_volatile(b);
        }
    }
    Some(())
}

/// `mode=test-mmu-b`: exercise [`copy_from_user`], [`copy_to_user`], and a deliberate unmapped access in the user test window
/// (handler skips `ELR+4` — see `main.rs`).
///
/// # Safety
/// After [`super::mmu::init_identity_el1`]; not concurrent with the scheduler (single-threaded boot call).
pub unsafe fn mmu_b_smoke() {
    const PA: u64 = super::DTB_RAM_BASE + 0xc0_0000;
    unsafe {
        (PA as *mut u64).write_volatile(0x0000_55AA);
    }
    let a = unsafe { Aspace::new_with_user_page(USER_GIB4_BASE, PA, true) }
        .expect("mmu-b smoke aspace");
    let root = a.root_phys();
    unsafe {
        core::arch::asm!("msr TTBR0_EL1, {}", in(reg) root, options(nostack));
    }
    super::mmu::tlb_invalidate_local_el1();
    let mut b = [0u8; 8];
    let _ = copy_from_user(&mut b, root, USER_GIB4_BASE);
    let w = [0x22u8, 0x22];
    let _ = copy_to_user(&w, root, USER_GIB4_BASE);
    // Second 4 KiB in the same 2 MiB L3 is unmapped — expect sync fault, then `mmu_b_try_handle_user_data_abort`.
    let _bad = unsafe { core::ptr::read_volatile(0x1_0000_2000u64 as *const u64) };
    let _ = _bad;
    let def = super::mmu::default_kernel_ttbr0();
    unsafe {
        core::arch::asm!("msr TTBR0_EL1, {}", in(reg) def, options(nostack));
    }
    super::mmu::tlb_invalidate_local_el1();
}

#[cfg(test)]
mod tests {
    use super::USER_GIB4_BASE;

    #[test]
    fn l1_index_for_1gib_window() {
        assert_eq!(USER_GIB4_BASE >> 30, 4);
    }
}

/// Four contiguous frames: root, L2, image/stack L3, heap L3.
/// # Safety
/// Caller owns four zeroed aligned pages, inaccessible to other tasks.
pub unsafe fn new_root(root: u64) {
    unsafe {
        let l1 = root as *mut u64;
        core::ptr::copy_nonoverlapping(kernel_l1_slice().as_ptr(), l1, 512);
        l1.add(GIB4_L1).write(pte_l1_table_for_pa(root + 4096));
        let l2 = (root + 4096) as *mut u64;
        l2.write(pte_l1_table_for_pa(root + 8192));
        l2.add(1).write(pte_l1_table_for_pa(root + 12288));
    }
}
/// # Safety
/// Inactive, owned new_root; page belongs to this image exclusively.
pub unsafe fn map_private(root: u64, index: usize, pa: u64, flags: u32) {
    assert!(index < 512 && matches!(flags, 4..=6) && pa & 4095 == 0);
    let mut pte = super::mmu::user_leaf(pa, flags != 6);
    if flags == 4 {
        pte |= 1 << 54;
    } // user RO with UXN
    unsafe {
        let e = ((root + 8192) as *mut u64).add(index);
        assert_eq!(e.read(), 0);
        e.write(pte);
    }
}
/// # Safety
/// Caller holds this root live. No concurrent mutation of its image L3.
pub unsafe fn private_frame(root: u64, index: usize, write: bool) -> Option<usize> {
    if index >= 512 {
        return None;
    }
    let e = unsafe { ((root + 8192) as *const u64).add(index).read() };
    if e & 0x43 != 0x43 || (write && e & 128 != 0) {
        return None;
    }
    Some((e & 0x0000_ffff_ffff_f000) as usize)
}
/// # Safety
/// Owned job root; shoot down before releasing an unmapped frame.
pub unsafe fn heap_leaf(root: u64, frame: Option<u64>) {
    unsafe { heap_run(root, 1, 1, frame) }
}
/// # Safety
/// Only for the current pinned job in EL1. Caller must invalidate the ASID
/// before returning frames to the allocator or resuming EL0.
pub unsafe fn heap_run(root: u64, first: usize, len: usize, frame: Option<u64>) {
    assert!((first == 1 && len == 1) || (first >= 4 && first + len <= 512));
    let table = |entry: u64| (entry & 0x0000_ffff_ffff_f000) as *mut u64;
    unsafe {
        let l2 = table((root as *const u64).add(GIB4_L1).read());
        let l3 = table(l2.add(1).read());
        for k in 0..len {
            let leaf = l3.add(first + k);
            assert_eq!(leaf.read_volatile() == 0, frame.is_some());
            leaf.write_volatile(
                frame.map_or(0, |pa| super::mmu::user_leaf(pa + 4096 * k as u64, false)),
            );
        }
    }
}

// Dynamic process thread stacks: one private L3 per directory slot.
// Safety: caller holds the process mapping lock and owns the entire run.
pub unsafe fn thread_stack(root: u64, slot: usize, pages: usize, run: Option<usize>) -> u64 {
    assert!(slot < 16 && (1..=64).contains(&pages));
    let bank = 2 + slot;
    unsafe {
        let desc = ((root + 4096) as *mut u64).add(bank);
        assert_eq!(desc.read_volatile() == 0, run.is_some());
        if let Some(pa) = run {
            for k in 0..pages {
                ((pa as *mut u64).add(512 - pages + k))
                    .write(super::mmu::user_leaf((pa + (1 + k) * 4096) as u64, false));
            }
            core::arch::asm!("dsb ishst");
            desc.write_volatile(pte_l1_table_for_pa(pa as u64));
        } else {
            desc.write_volatile(0);
        }
        core::arch::asm!("dsb ishst", "isb");
    }
    USER_GIB4_BASE + (((bank + 1) as u64) << 21) - 16
}
/// Safety: serialized with all changes to this process's page tables.
pub unsafe fn job_leaf(root: u64, va: u64) -> Option<u64> {
    let offset = va.checked_sub(USER_GIB4_BASE)?;
    if offset >= 18 << 21 {
        return None;
    }
    unsafe {
        let d = ((root + 4096) as *const u64)
            .add((offset >> 21) as usize)
            .read_volatile();
        if d & 3 != 3 {
            return None;
        }
        let p = ((d & 0xffff_f000) as *const u64)
            .add(((offset >> 12) & 511) as usize)
            .read_volatile();
        (p & 0x43 == 0x43).then_some(p)
    }
}

/// Dedicated L2 slots 32..47. All mappings are nG, PXN and UXN.
/// # Safety
/// Caller owns an empty slot and a zeroed L3, holding the SHM lock.
pub unsafe fn shared_install(
    root: u64,
    slot: usize,
    l3: usize,
    base: usize,
    pages: usize,
    write: bool,
    noncacheable: bool,
) -> u64 {
    assert!(slot < 16 && (1..=512).contains(&pages));
    let bank = 32 + slot;
    unsafe {
        let d = ((root + 4096) as *mut u64).add(bank);
        assert_eq!(d.read_volatile(), 0);
        for k in 0..pages {
            let leaf = super::mmu::user_leaf((base + k * 4096) as u64, !write) | (1 << 54);
            let leaf = if noncacheable { leaf | (2 << 2) } else { leaf };
            (l3 as *mut u64).add(k).write(leaf);
        }
        core::arch::asm!("dsb ishst");
        d.write_volatile(pte_l1_table_for_pa(l3 as u64));
        core::arch::asm!("dsb ishst", "isb");
    }
    USER_GIB4_BASE + ((bank as u64) << 21)
}
/// # Safety
/// Live root, matching ASID and exclusive SHM slot ownership.
pub unsafe fn shared_remove(root: u64, slot: usize, asid: usize) {
    assert!(slot < 16 && (1..=16).contains(&asid));
    unsafe {
        let d = ((root + 4096) as *mut u64).add(32 + slot);
        assert_ne!(d.read_volatile(), 0);
        d.write_volatile(0);
        core::arch::asm!("dsb ishst","tlbi aside1is, {}","dsb ish","isb",in(reg)(asid as u64)<<48,options(nostack));
    }
}

/// Inspect at most one L3. Return (first page, exclusive end, ELF flags).
/// # Safety
/// Caller pins the live root and serializes leaf updates including SHM.
pub unsafe fn inspect_range(root: u64, bank: usize, start: usize) -> Option<(usize, usize, u64)> {
    if !matches!(bank,0..=17|32..=48) || start >= 512 {
        return None;
    }
    let d = unsafe { ((root + 4096) as *const u64).add(bank).read_volatile() };
    if d & 3 != 3 {
        return None;
    }
    let flags = |k: usize| {
        let p = unsafe { ((d & 0xffff_f000) as *const u64).add(k).read_volatile() };
        if p & 0x43 != 0x43 {
            0
        } else {
            4 | (u64::from(p & 128 == 0) << 1) | u64::from(p & (1 << 54) == 0)
        }
    };
    let first = (start..512).find(|&k| flags(k) != 0)?;
    let f = flags(first);
    let end = (first + 1..512).find(|&k| flags(k) != f).unwrap_or(512);
    Some((first, end, f))
}

/// # Safety
/// Caller owns the private L3 and the current process's reserved L2 slot.
/// None means the fixed UART page, never a caller-provided device address.
#[cfg(feature = "smp")]
pub unsafe fn driver_install(root: u64, l3: usize, run: Option<(usize, usize)>) -> u64 {
    unsafe {
        let d = ((root + 4096) as *mut u64).add(48);
        assert_eq!(d.read_volatile(), 0);
        (l3 as *mut u8).write_bytes(0, 4096);
        if let Some((pa, pages)) = run {
            assert!((1..=64).contains(&pages));
            for k in 0..pages {
                (l3 as *mut u64)
                    .add(k)
                    .write(super::mmu::user_leaf((pa + k * 4096) as u64, false));
            }
        } else {
            (l3 as *mut u64).write(super::mmu::driver_uart_leaf())
        }
        core::arch::asm!("dsb ishst");
        d.write_volatile(pte_l1_table_for_pa(l3 as u64));
        core::arch::asm!("dsb ishst", "isb");
    }
    USER_GIB4_BASE + (48 << 21)
}
/// Maps `pages` consecutive device pages from `pa` into the driver bank.
///
/// # Safety
/// Caller owns the private L3 and the current process's reserved L2 slot. `pa` is a
/// kernel-chosen controller window, never a caller-provided address.
#[cfg(feature = "smp")]
pub unsafe fn driver_install_device(root: u64, l3: usize, pa: u64, pages: usize) -> u64 {
    unsafe {
        let d = ((root + 4096) as *mut u64).add(48);
        assert_eq!(d.read_volatile(), 0);
        assert!((1..=64).contains(&pages));
        (l3 as *mut u8).write_bytes(0, 4096);
        for k in 0..pages {
            (l3 as *mut u64)
                .add(k)
                .write(super::mmu::driver_device_leaf(pa + (k * 4096) as u64));
        }
        core::arch::asm!("dsb ishst");
        d.write_volatile(pte_l1_table_for_pa(l3 as u64));
        core::arch::asm!("dsb ishst", "isb");
    }
    USER_GIB4_BASE + (48 << 21)
}
/// # Safety
/// Live root and ASID, exclusive device owner with mapping installed.
#[cfg(feature = "smp")]
pub unsafe fn driver_remove(root: u64, asid: usize) {
    unsafe {
        let d = ((root + 4096) as *mut u64).add(48);
        assert_ne!(d.read_volatile(), 0);
        d.write_volatile(0);
        core::arch::asm!("dsb ishst","tlbi aside1is, {}","dsb ish","isb",in(reg)(asid as u64)<<48,options(nostack));
    }
}

/// # Safety
/// Caller owns bank 49, a zeroed L3 and a pinned pair of frames.
pub unsafe fn bare_link(root: u64, l3: usize, base: usize, producer: bool) -> u64 {
    unsafe {
        let d = ((root + 4096) as *mut u64).add(49);
        assert_eq!(d.read_volatile(), 0);
        for i in 0..2 {
            let leaf =
                super::mmu::user_leaf((base + i * 4096) as u64, i == 0 && !producer) | (1 << 54);
            (l3 as *mut u64).add(i).write(leaf);
        }
        core::arch::asm!("dsb ishst");
        d.write_volatile(pte_l1_table_for_pa(l3 as u64));
        core::arch::asm!("dsb ishst", "isb");
    }
    USER_GIB4_BASE + (49 << 21)
}
/// # Safety
/// Matching client ASID, exclusive bank and live root.
pub unsafe fn bare_unlink(root: u64, asid: usize) {
    unsafe {
        ((root + 4096) as *mut u64).add(49).write_volatile(0);
        core::arch::asm!("dsb ishst","tlbi aside1is, {}","dsb ish","isb",in(reg)(asid as u64)<<48,options(nostack));
    }
}
