//! EL1 stage-1 map for QEMU `virt` (4 KiB granule) — `mmu-a` bring-up and **stage-1B** (`mmu-b`) extensions.
//! Translation starts at **level 1** for `T0SZ=25` (39-bit) — `TTBR0_EL1` holds the **L1** table (ARM DDI0487 Table D4-12).
//! Stage 1B adds per–address space roots cloned from a shared **kernel** template; see `docs/stage-1b-aspace.md`.

use core::arch::asm;
use core::ptr::addr_of;

#[cfg(board = "rpi_zero2w")]
use super::LOCAL_BASE;
use super::{DTB_RAM_BASE, RAM_IDENTITY_SIZE};
#[cfg(not(board = "rpi_zero2w"))]
use super::{GICD_BASE, PL011_BASE};

/// [`TCR_EL1`] bit 23 — TTBR1_EL1 disabled so upper VA does not silently hit an empty TTBR1.
pub const TCR_EL1_EPD1_TTBR1_DISABLED: u64 = 1 << 23;

const SCTLR_EL1_M: u64 = 1 << 0;
const SCTLR_EL1_C: u64 = 1 << 2;
const SCTLR_EL1_I: u64 = 1 << 12;

const TCR_T0SZ_25: u64 = 25;
const TCR_IPS_40BIT: u64 = 2 << 32;
const TCR_TG0_4K: u64 = 0 << 14;
const TCR_SH0_INNER: u64 = 3 << 12;
const TCR_ORGN0_WBWA: u64 = 1 << 10;
const TCR_IRGN0_WBWA: u64 = 1 << 8;

const MAIR_ATTR0_NORMAL_WB: u64 = 0xFF;
const MAIR_ATTR1_DEVICE_NGNRNE: u64 = 0x00;

const DESC_L3_PAGE: u64 = 0b11;
const DESC_L2_BLOCK: u64 = 0b01;
const DESC_TABLE: u64 = 0b11;

const AP_RW_EL1: u64 = 0b00 << 6;
const AP_RO_EL1: u64 = 0b10 << 6;
/// `AP[2:1]` for EL1+0 stage-1 page descriptors used by `mmu-b` test mappings (EL1-only execution).
pub const PTE_AP_RW_EL1: u64 = AP_RW_EL1;
pub const PTE_AP_RO_EL1: u64 = AP_RO_EL1;

const ATTR_NORMAL: u64 = 0;
const ATTR_DEVICE: u64 = 1;

unsafe extern "C" {
    static __text_boot_start: u8;
    static __text_start: u8;
    static __text_end: u8;
    static __rodata_start: u8;
    static __rodata_end: u8;
    static __data_start: u8;
    static __stack_top: u8;
}

/// Early boot + stage-1B aspace table pages. First [`KERNEL_PTE_EARLY_PAGES`] pages are the audited `mmu-a` layout; the rest
/// are allocated by [`alloc_pt_page`] for up to [`MAX_ASPACES`] logical address spaces (see `docs/stage-1b-aspace.md`).
pub const KERNEL_PTE_EARLY_PAGES: usize = 6;
/// Invariant: named pool for stage-1B (meeting Ferrum).
pub const STAGE1B_EXTRA_PT_PAGES: usize = 64;
const PTE_POOL_PAGE_COUNT: usize = KERNEL_PTE_EARLY_PAGES + STAGE1B_EXTRA_PT_PAGES;

/// Page-table pool: `KERNEL_PTE_EARLY_PAGES` + `STAGE1B_EXTRA_PT_PAGES` 4 KiB pages (see `init_identity_el1` / aspace).
#[repr(C, align(4096))]
struct PtePool {
    words: [u64; 512 * PTE_POOL_PAGE_COUNT],
}

#[cfg_attr(target_os = "none", unsafe(link_section = ".bss.mmu_early"))]
static mut PTE_POOL: PtePool = PtePool {
    words: [0u64; 512 * PTE_POOL_PAGE_COUNT],
};

static mut POOL_BUMP: usize = KERNEL_PTE_EARLY_PAGES;

#[inline]
pub fn dsb_sy() {
    unsafe { asm!("dsb sy", options(nostack)) }
}

#[inline]
pub fn isb_step() {
    unsafe { asm!("isb", options(nostack)) }
}

/// Local EL1 invalidation (no SMP shootdown — `mmu-a` non-goal).
#[inline]
pub fn tlb_invalidate_local_el1() {
    unsafe {
        asm!("tlbi vmalle1", options(nostack));
    }
    dsb_sy();
    isb_step();
}

#[inline]
fn dsb_ishst() {
    unsafe { asm!("dsb ishst", options(nostack)) }
}

#[inline]
fn pte_l1_table(pa: u64) -> u64 {
    (pa & 0xffff_f000) | DESC_TABLE
}

#[inline]
fn pte_l2_table(pa: u64) -> u64 {
    (pa & 0xffff_f000) | DESC_TABLE
}

#[inline]
fn pte_l3_page(pa: u64, attr: u64, ap: u64, pxn: u64, uxn: u64) -> u64 {
    // TCR_EL1.IPS = 40 bits. PCI windows can live above 4 GiB.
    let mut e = pa & 0x00ff_ffff_f000;
    e |= DESC_L3_PAGE;
    e |= attr << 2;
    e |= 1 << 5;
    e |= ap;
    e |= 3 << 8;
    e |= 1 << 10;
    e |= (uxn & 1) << 54;
    e |= (pxn & 1) << 53;
    e
}

#[inline]
fn pte_l2_block(pa: u64, attr: u64, ap: u64, pxn: u64, uxn: u64, sh: u64) -> u64 {
    let mut e = pa & 0xffff_ffe0_0000;
    e |= DESC_L2_BLOCK;
    e |= attr << 2;
    e |= 1 << 5;
    e |= ap;
    e |= sh << 8;
    e |= 1 << 10;
    e |= (uxn & 1) << 54;
    e |= (pxn & 1) << 53;
    e
}

#[inline]
fn pages_overlap(page: u64, start: u64, end: u64) -> bool {
    let pe = page + 4096;
    start < pe && end > page
}

fn classify_l3_page(
    page: u64,
    tboot: u64,
    tend: u64,
    rstart: u64,
    rend: u64,
    dstart: u64,
    stack_top: u64,
) -> u64 {
    let uxn = 1u64;
    if pages_overlap(page, tboot, tend) {
        return pte_l3_page(page, ATTR_NORMAL, AP_RO_EL1, 0, uxn);
    }
    if pages_overlap(page, tend, rstart) && tend < rstart {
        return pte_l3_page(page, ATTR_NORMAL, AP_RO_EL1, 1, uxn);
    }
    if pages_overlap(page, rstart, rend) {
        return pte_l3_page(page, ATTR_NORMAL, AP_RO_EL1, 1, uxn);
    }
    if pages_overlap(page, dstart, stack_top) {
        return pte_l3_page(page, ATTR_NORMAL, AP_RW_EL1, 1, uxn);
    }
    #[cfg(any(board = "rpi4", board = "rpi_zero2w"))]
    if page == 0 {
        return pte_l3_page(0, ATTR_NORMAL, AP_RW_EL1, 1, 1);
    }
    if pages_overlap(page, DTB_RAM_BASE, tboot) {
        return pte_l3_page(page, ATTR_NORMAL, AP_RO_EL1, 1, uxn);
    }
    pte_l3_page(page, ATTR_NORMAL, AP_RW_EL1, 1, uxn)
}

/// Physical address of `TTBR0_EL1` after [`init_identity_el1`] (for default kernel-only threads).
#[cfg(all(target_os = "none", not(test)))]
static mut DEFAULT_KERNEL_TTBR0: u64 = 0;

/// # Safety
/// Must run once at EL1 before any user of the identity map (UART MMIO, DTB walk, etc.).
pub unsafe fn init_identity_el1() {
    let tboot = addr_of!(__text_boot_start) as u64;
    let tstart = addr_of!(__text_start) as u64;
    let tend = addr_of!(__text_end) as u64;
    let rstart = addr_of!(__rodata_start) as u64;
    let rend = addr_of!(__rodata_end) as u64;
    let dstart = addr_of!(__data_start) as u64;
    let stack_top = addr_of!(__stack_top) as u64;

    let pool_ptr = addr_of!(PTE_POOL) as usize;
    debug_assert_eq!(pool_ptr & 0xfff, 0);
    debug_assert!(tboot <= tstart && tstart <= tend);

    // First `KERNEL_PTE_EARLY_PAGES` pages = 24 KiB (audited `mmu-a` contract) + extended pool after.
    const PAGES: usize = KERNEL_PTE_EARLY_PAGES;
    const _: () = assert!(
        PAGES == 6,
        "KERNEL_PTE_EARLY_PAGES is part of the audited bring-up contract"
    );

    let pool_base = pool_ptr;
    let l1 = pool_base;
    let l2_mmio = pool_base + 0x1000;
    let l2_ram = pool_base + 0x2000;
    let l3_ram = pool_base + 0x3000;

    let l1_tbl = unsafe { core::slice::from_raw_parts_mut(l1 as *mut u64, 512) };
    let l2_m = unsafe { core::slice::from_raw_parts_mut(l2_mmio as *mut u64, 512) };
    let l2_r = unsafe { core::slice::from_raw_parts_mut(l2_ram as *mut u64, 512) };
    let l3 = unsafe { core::slice::from_raw_parts_mut(l3_ram as *mut u64, 512) };

    l1_tbl.fill(0);
    l2_m.fill(0);
    l2_r.fill(0);
    l3.fill(0);

    #[cfg(board = "rpi_zero2w")]
    {
        // RAM (0..512 MiB) and BCM283x low peripherals (0x3f00_0000) share GiB 0 —
        // one L2; never map virt PCI windows (they punch holes in guest RAM).
        l1_tbl[0] = pte_l1_table(l2_ram as u64);
        l1_tbl[1] = pte_l1_table(l2_mmio as u64);
        l2_m[0] = pte_l2_block(LOCAL_BASE, ATTR_DEVICE, AP_RW_EL1, 1, 1, 0);
        // 0x3f00_0000..0x4000_0000 — UART, ARMCTRL, DWC2, …
        for i in (0x3f00_0000u64 >> 21)..(0x4000_0000u64 >> 21) {
            let pa = i << 21;
            l2_r[(i as usize) & 511] = pte_l2_block(pa, ATTR_DEVICE, AP_RW_EL1, 1, 1, 0);
        }
    }
    #[cfg(not(board = "rpi_zero2w"))]
    {
        l1_tbl[(GICD_BASE >> 30) as usize] = pte_l1_table(l2_mmio as u64);
        l1_tbl[(DTB_RAM_BASE >> 30) as usize] = pte_l1_table(l2_ram as u64);

        let gic_block = (GICD_BASE >> 21) << 21;
        let uart_block = (PL011_BASE >> 21) << 21;
        let gic_ix = (gic_block >> 21) as usize & 511;
        let uart_ix = (uart_block >> 21) as usize & 511;
        /*
         * Device memory still needs a writable AP encoding on some EL1 stage-1 paths (QEMU `virt`
         * PL011/GIC stores faulted with `AP_RO` in bring-up — the Throne cares about working MMIO).
         */
        l2_m[gic_ix] = pte_l2_block(gic_block, ATTR_DEVICE, AP_RW_EL1, 1, 1, 0);
        #[cfg(all(feature = "smp", board = "qemu_virt"))]
        {
            l2_m[0xa000000 >> 21] = pte_l2_block(0xa000000, ATTR_DEVICE, AP_RW_EL1, 1, 1, 0);
        }
        l2_m[uart_ix] = pte_l2_block(uart_block, ATTR_DEVICE, AP_RW_EL1, 1, 1, 0);
        #[cfg(board = "rpi4")]
        {
            #[cfg(feature = "smp")]
            {
                l2_m[(0xfd40_0000u64 >> 21) as usize & 511] =
                    pte_l2_block(0xfd40_0000, ATTR_DEVICE, AP_RW_EL1, 1, 1, 0);
            }
            #[cfg(feature = "smp")]
            {
                l2_m[(0xfe00_0000u64 >> 21) as usize & 511] =
                    pte_l2_block(0xfe00_0000, ATTR_DEVICE, AP_RW_EL1, 1, 1, 0);
            }
            l2_m[(0xfe80_0000u64 >> 21) as usize & 511] =
                pte_l2_block(0xfe80_0000, ATTR_DEVICE, AP_RW_EL1, 1, 1, 0);
        }
    }

    l2_r[0] = pte_l2_table(l3_ram as u64);
    let ram_2mb_slots = (RAM_IDENTITY_SIZE / (2 * 1024 * 1024)) as usize;
    debug_assert!(ram_2mb_slots >= 2);
    for i in 1..ram_2mb_slots {
        let base = DTB_RAM_BASE + (i as u64) * 2 * 1024 * 1024;
        l2_r[i] = pte_l2_block(base, ATTR_NORMAL, AP_RW_EL1, 1, 1, 3);
    }
    #[cfg(board = "rpi_zero2w")]
    {
        // Re-assert device slots after RAM fill (indices 1..8 only above).
        for i in (0x3f00_0000u64 >> 21)..(0x4000_0000u64 >> 21) {
            let pa = i << 21;
            l2_r[(i as usize) & 511] = pte_l2_block(pa, ATTR_DEVICE, AP_RW_EL1, 1, 1, 0);
        }
    }

    let ram_low = DTB_RAM_BASE;
    for i in 0..512 {
        let page = ram_low + (i as u64) * 4096;
        l3[i] = classify_l3_page(page, tboot, tend, rstart, rend, dstart, stack_top);
    }

    dsb_ishst();
    isb_step();

    let ttbr = (l1 as u64) & 0xffff_f000;
    unsafe {
        activate_identity(ttbr);
    }
    unsafe {
        DEFAULT_KERNEL_TTBR0 = ttbr;
        #[cfg(any(board = "rpi4", board = "rpi_zero2w"))]
        asm!("dc cvac, {}", "dsb sy", in(reg)addr_of!(DEFAULT_KERNEL_TTBR0),options(nostack));
    }
}

/// After [`init_identity_el1`]: default root (PA of L1) for kernel-only tasks and `ttbr0_root == 0`.
#[inline]
pub fn default_kernel_ttbr0() -> u64 {
    #[cfg(all(target_os = "none", not(test)))]
    unsafe {
        return DEFAULT_KERNEL_TTBR0;
    }
    #[cfg(any(not(target_os = "none"), test))]
    {
        0
    }
}

/// One 4 KiB page from the shared page-table pool for stage-1B (returns **physical** base, 4 KiB-aligned).
///
/// # Safety
/// Only after [`init_identity_el1`]; single-threaded boot / no concurrent use.
pub unsafe fn alloc_pt_page() -> Option<u64> {
    unsafe {
        let bump = POOL_BUMP;
        if bump >= PTE_POOL_PAGE_COUNT {
            return None;
        }
        let pool_ptr = addr_of!(PTE_POOL) as usize;
        let off = bump * 4096;
        POOL_BUMP = bump + 1;
        Some((pool_ptr + off) as u64)
    }
}

/// L1 slice (512 entries) backing the boot-time identity map — for template clone in `mmu-b`.
#[inline]
pub unsafe fn kernel_l1_slice() -> &'static [u64; 512] {
    let pool_ptr = addr_of!(PTE_POOL) as usize;
    // First page is L1 (see `init_identity_el1` layout `l1`).
    unsafe { &*(pool_ptr as *const [u64; 512]) }
}

#[inline]
pub fn pte_l1_table_for_pa(pa: u64) -> u64 {
    pte_l1_table(pa)
}

/// Level-3 4 KiB page descriptor: normal memory, `ATTR_NORMAL`, AP from [`PTE_AP_RW_EL1`].
#[inline]
pub fn pte_l3_page_el1(map_pa: u64, ap: u64, uxn: u64) -> u64 {
    pte_l3_page(map_pa, ATTR_NORMAL, ap, 1, uxn)
}

/// Install a completed identity map on this PE without rebuilding the tables.
///
/// # Safety
/// Caller runs at EL1 with translation off. The root must be live, visible to
/// this PE and identity-map the executing code and its private stack.
pub unsafe fn activate_identity(ttbr: u64) {
    let mair: u64 = MAIR_ATTR0_NORMAL_WB | (MAIR_ATTR1_DEVICE_NGNRNE << 8) | (0x44 << 16); // Attr2: Normal NC
    unsafe {
        asm!("msr MAIR_EL1, {}", in(reg) mair, options(nostack));
    }

    let tcr: u64 = TCR_T0SZ_25
        | TCR_IPS_40BIT
        | TCR_TG0_4K
        | TCR_SH0_INNER
        | TCR_ORGN0_WBWA
        | TCR_IRGN0_WBWA
        | TCR_EL1_EPD1_TTBR1_DISABLED;
    unsafe {
        asm!("msr TCR_EL1, {}", in(reg) tcr, options(nostack));
    }

    unsafe {
        asm!("msr TTBR0_EL1, {}", in(reg) ttbr, options(nostack));
    }

    dsb_sy();
    isb_step();

    tlb_invalidate_local_el1();

    dsb_sy();
    isb_step();

    let mut sctlr: u64;
    unsafe {
        asm!("mrs {}, SCTLR_EL1", out(reg) sctlr, options(nostack));
    }
    sctlr |= SCTLR_EL1_M | SCTLR_EL1_C | SCTLR_EL1_I;
    unsafe {
        asm!("msr SCTLR_EL1, {}", in(reg) sctlr, options(nostack));
    }

    dsb_sy();
    isb_step();
}

pub(super) fn user_leaf(pa: u64, code: bool) -> u64 {
    // AP=11: user RO. AP=01: user RW. Never execute via EL1.
    let ap = if code { 3 << 6 } else { 1 << 6 };
    pte_l3_page(pa, ATTR_NORMAL, ap, 1, u64::from(!code)) | (1 << 11) // nG: ASID-local
}

/// Why [`map_device_block_2m`] refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MapError {
    /// `pa` is not 2 MiB aligned.
    Unaligned,
    /// The L1 slot is a user bank, a 1 GiB block, or the L2 slot holds another mapping.
    Occupied,
    /// The page-table pool is empty.
    NoPage,
}

/// Map one 2 MiB Device block (EL1 RW, never executable) into the kernel identity map.
/// Idempotent for the same `pa`.
/// # Safety
/// CPU0 only, at boot before roots are cloned (same rule as [`configure_ram`]).
pub unsafe fn map_device_block_2m(pa: u64) -> Result<(), MapError> {
    const BLOCK: u64 = 2 << 20;
    if pa % BLOCK != 0 {
        return Err(MapError::Unaligned);
    }
    let l1_ix = (pa >> 30) as usize;
    if l1_ix >= 512 || pa >> 30 == super::aspace::USER_GIB4_BASE >> 30 {
        return Err(MapError::Occupied);
    }
    let desc = pte_l2_block(pa, ATTR_DEVICE, AP_RW_EL1, 1, 1, 0);
    unsafe {
        let root = default_kernel_ttbr0() as *mut u64;
        let l1e = root.add(l1_ix).read_volatile();
        let l2 = match l1e & 3 {
            0 => {
                let t = alloc_pt_page().ok_or(MapError::NoPage)? as *mut u64;
                t.write_bytes(0, 512);
                dsb_ishst();
                root.add(l1_ix).write_volatile(pte_l1_table(t as u64));
                t
            }
            3 => (l1e & 0x0000_ffff_ffff_f000) as *mut u64,
            _ => return Err(MapError::Occupied),
        };
        let slot = l2.add(((pa >> 21) & 511) as usize);
        match slot.read_volatile() {
            0 => slot.write_volatile(desc),
            d if d == desc => {}
            _ => return Err(MapError::Occupied),
        }
        dsb_ishst();
        tlb_invalidate_local_el1();
    }
    Ok(())
}

/// Map the 2 MiB RAM blocks that hold the boot DTB so `ram::init` can read it before
/// [`configure_ram`] extends the identity map. Returns `false` unless `pa` points at a
/// valid FDT header below the peripheral window.
/// # Safety
/// CPU0 only, once, before [`configure_ram`]. The caller guarantees `pa` is the `x0` value.
#[cfg(board = "rpi_zero2w")]
pub unsafe fn map_boot_blob(pa: u64) -> bool {
    use crate::fdt::boot_blob_blocks;
    const LIMIT: u64 = 0x3f00_0000;
    const FDT_MAGIC: u32 = 0xd00d_feed;
    const FDT_MAX: u64 = 16 << 20;
    if pa % 8 != 0 {
        return false;
    }
    let map = |first: u64, end: u64| unsafe {
        // Same descriptor as `configure_ram`, so the later pass rewrites an identical value.
        let l2 = (default_kernel_ttbr0() as *mut u64).add(2 * 512);
        for blk in (first..end).step_by(2 << 20) {
            let slot = l2.add((blk >> 21) as usize);
            if blk >= RAM_IDENTITY_SIZE && slot.read_volatile() == 0 {
                slot.write_volatile(pte_l2_block(blk, ATTR_NORMAL, AP_RW_EL1, 1, 1, 3));
            }
        }
        dsb_ishst();
        tlb_invalidate_local_el1();
    };
    let Some((first, end)) = boot_blob_blocks(pa, 8, LIMIT) else {
        return false;
    };
    map(first, end);
    let (magic, total) = unsafe {
        (
            u32::from_be((pa as *const u32).read_volatile()),
            u32::from_be(((pa + 4) as *const u32).read_volatile()),
        )
    };
    if magic != FDT_MAGIC || u64::from(total) > FDT_MAX {
        return false;
    }
    let Some((first, end)) = boot_blob_blocks(pa, u64::from(total), LIMIT) else {
        return false;
    };
    map(first, end);
    true
}

/// Extend the low bootstrap map exactly to the end of the DT bank.
/// # Safety
/// CPU0 only, before cloning roots, once. Never replace a live descriptor.
pub unsafe fn configure_ram(bytes: u64) {
    const BLOCK: u64 = 2 << 20;
    assert!(bytes >= RAM_IDENTITY_SIZE && bytes <= 3 << 30 && bytes % 4096 == 0);
    unsafe {
        let root = default_kernel_ttbr0() as *mut u64;
        let mut table = root.add(2 * 512);
        for i in RAM_IDENTITY_SIZE / BLOCK..bytes.div_ceil(BLOCK) {
            if i % 512 == 0 {
                table = alloc_pt_page().expect("L2") as *mut u64;
                table.write_bytes(0, 512);
                dsb_ishst();
                root.add((DTB_RAM_BASE >> 30) as usize + (i / 512) as usize)
                    .write_volatile(pte_l1_table(table as u64));
            }
            let pa = DTB_RAM_BASE + i * BLOCK;
            let left = bytes - i * BLOCK;
            let desc = if left >= BLOCK {
                pte_l2_block(pa, ATTR_NORMAL, AP_RW_EL1, 1, 1, 3)
            } else {
                let tail = alloc_pt_page().expect("tail") as *mut u64;
                tail.write_bytes(0, 512);
                for k in 0..left / 4096 {
                    tail.add(k as usize).write(pte_l3_page(
                        pa + k * 4096,
                        ATTR_NORMAL,
                        AP_RW_EL1,
                        1,
                        1,
                    ));
                }
                dsb_ishst();
                pte_l2_table(tail as u64)
            };
            table.add((i % 512) as usize).write_volatile(desc);
        }
        dsb_ishst();
        tlb_invalidate_local_el1();
    }
    super::RAM_BYTES.store(bytes, core::sync::atomic::Ordering::Release);
}

#[cfg(feature = "smp")]
pub(super) fn driver_device_leaf(pa: u64) -> u64 {
    // Match the EL1 identity alias: Device, non-shareable. User RW, nG, NX.
    (pte_l3_page(pa, ATTR_DEVICE, 1 << 6, 1, 1) & !(3 << 8)) | (1 << 11)
}

#[cfg(feature = "smp")]
pub(super) fn driver_uart_leaf() -> u64 {
    driver_device_leaf(0x0904_0000)
}
