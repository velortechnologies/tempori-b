//! Identity EL1 stage-1 map for QEMU `virt` (PA==VA, 4 KiB granule).
//! Translation starts at **level 1** for `T0SZ=25` (39-bit) — `TTBR0_EL1` holds the **L1** table (ARM DDI0487 Table D4-12).

use core::arch::asm;
use core::ptr::addr_of;

use super::{
    DTB_RAM_BASE, GIC_MMIO_SIZE, GICD_BASE, GICR_BASE, KERNEL_LINK_ADDR, PL011_BASE, PL011_SIZE,
    RAM_IDENTITY_SIZE, UART_SLOT_SIZE,
};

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

/// Page-table pool: see module-level arithmetic in [`init_identity_el1`].
#[repr(C, align(4096))]
struct PtePool {
    /// 6 × 4 KiB = 24 KiB — all tables 4 KiB aligned within this blob.
    words: [u64; 512 * 6],
}

#[cfg_attr(target_os = "none", unsafe(link_section = ".bss.mmu_early"))]
static mut PTE_POOL: PtePool = PtePool {
    words: [0u64; 512 * 6],
};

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
    let mut e = pa & 0xffff_f000;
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
    if pages_overlap(page, DTB_RAM_BASE, tboot) {
        return pte_l3_page(page, ATTR_NORMAL, AP_RO_EL1, 1, uxn);
    }
    pte_l3_page(page, ATTR_NORMAL, AP_RW_EL1, 1, uxn)
}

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

    // Pool = 6 × 4 KiB pages = 24 KiB:
    // - L1 (TTBR0 with start level 1): 1 page.
    // - L2 for GiB#0 (MMIO window): 1 page.
    // - L2 for GiB#1 (RAM @ 0x4000_0000): 1 page.
    // - L3 for the first 2 MiB of RAM (DTB + image + `.bss.mmu_early` + `.bss` + stacks): 1 page.
    // - Two spare pages for future L3 splits / alignment without resizing the blob blindly.
    const PAGES: usize = 6;
    const _: () = assert!(
        PAGES == 6,
        "mmu-a pool page count is part of the audited bring-up contract"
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

    l1_tbl[0] = pte_l1_table(l2_mmio as u64);
    l1_tbl[1] = pte_l1_table(l2_ram as u64);

    let gic_block = (GICD_BASE >> 21) << 21;
    let uart_block = (PL011_BASE >> 21) << 21;
    let gic_ix = (gic_block >> 21) as usize;
    let uart_ix = (uart_block >> 21) as usize;
    /*
     * Device memory still needs a writable AP encoding on some EL1 stage-1 paths (QEMU `virt`
     * PL011/GIC stores faulted with `AP_RO` in bring-up — the Throne cares about working MMIO).
     */
    l2_m[gic_ix] = pte_l2_block(gic_block, ATTR_DEVICE, AP_RW_EL1, 1, 1, 0);
    l2_m[uart_ix] = pte_l2_block(uart_block, ATTR_DEVICE, AP_RW_EL1, 1, 1, 0);

    l2_r[0] = pte_l2_table(l3_ram as u64);
    let ram_2mb_slots = (RAM_IDENTITY_SIZE / (2 * 1024 * 1024)) as usize;
    debug_assert!(ram_2mb_slots >= 2);
    for i in 1..ram_2mb_slots {
        let base = DTB_RAM_BASE + (i as u64) * 2 * 1024 * 1024;
        l2_r[i] = pte_l2_block(base, ATTR_NORMAL, AP_RW_EL1, 1, 1, 3);
    }

    let ram_low = DTB_RAM_BASE;
    for i in 0..512 {
        let page = ram_low + (i as u64) * 4096;
        l3[i] = classify_l3_page(page, tboot, tend, rstart, rend, dstart, stack_top);
    }

    dsb_ishst();
    isb_step();

    let mair: u64 = MAIR_ATTR0_NORMAL_WB | (MAIR_ATTR1_DEVICE_NGNRNE << 8);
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

    let ttbr = (l1 as u64) & 0xffff_f000;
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

    let _ = (
        KERNEL_LINK_ADDR,
        PL011_BASE,
        PL011_SIZE,
        GICD_BASE,
        GIC_MMIO_SIZE,
        UART_SLOT_SIZE,
        GICR_BASE,
    );
}
