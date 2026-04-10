#![no_std]
#![no_main]

mod asm;
mod sched;
mod time;

use core::arch::asm;
use core::mem::size_of;
use core::ptr::{addr_of, addr_of_mut, read_volatile, write_volatile};

use kernel::{
    BootMode, GICD_BASE, GICR_BASE, GICR_SGI_OFFSET, PL011_BASE, PPI_ARCH_TIMER,
    copy_chosen_bootargs, parse_boot_mode_from_bootargs, set_kernel_boot_mode,
};

/// Figlet `-f speed` “Nucleus paratus” from the forge scroll (`rtos/meetings/params` — Tabularium path; project **Temporis**), baked in at compile time.
const NUCLEUS_PARATUS_ASCII: &str = include_str!("../res/nucleus_banner.txt");

/// EL1 IRQ stack frame built in `vectors.s` (`sub sp, #272`): GPRs `x0..=x30`, `ELR_EL1`, `SPSR_EL1`, then 8-byte pad.
#[repr(C)]
pub struct El1IrqFrame {
    pub(crate) gpr: [u64; 31],
    pub(crate) elr_el1: u64,
    pub(crate) spsr_el1: u64,
    pub(crate) _pad: [u8; 8],
}

const _: () = assert!(size_of::<El1IrqFrame>() == 272);

// Stage 0+: vectors.s saves GPRs x0–x30, ELR_EL1, SPSR_EL1. FP/SIMD out of scope — see docs/stage-0.md.
unsafe extern "C" {
    static mut __bss_start: u8;
    static mut __bss_end: u8;
    static vectors: u8;
}

/// Zero the BSS segment before Rust static initializers are assumed valid.
///
/// # Safety
/// Must run exactly once at boot with `__bss_start` <= `__bss_end` and both in RAM.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boot_zero_bss() {
    let start = addr_of_mut!(__bss_start);
    let end = addr_of_mut!(__bss_end);
    // SAFETY: linker places `__bss_start`..`__bss_end` in RAM; range is non-overlapping with .data.
    let n = usize::try_from(unsafe { end.offset_from(start) }).unwrap_or(0);
    if n > 0 {
        unsafe {
            core::ptr::write_bytes(start, 0, n);
        }
    }
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        unsafe {
            asm!("wfi", options(nomem, nostack));
        }
    }
}

#[inline]
fn mmio_read32(addr: u64) -> u32 {
    unsafe { read_volatile(addr as *const u32) }
}

#[inline]
fn mmio_write32(addr: u64, v: u32) {
    unsafe { write_volatile(addr as *mut u32, v) }
}

mod uart {
    use super::{PL011_BASE, mmio_read32, mmio_write32};

    const UARTDR: u64 = 0x000;
    const UARTFR: u64 = 0x018;
    const UARTCR: u64 = 0x030;
    const UARTIBRD: u64 = 0x024;
    const UARTFBRD: u64 = 0x028;
    const UARTLCR_H: u64 = 0x02C;

    pub fn init() {
        let b = PL011_BASE;
        /* QEMU virt PL011 is already usable for many builds; keep explicit 115200-style init. */
        mmio_write32(b + UARTCR, 0);
        mmio_write32(b + UARTIBRD, 1);
        mmio_write32(b + UARTFBRD, 0);
        mmio_write32(b + UARTLCR_H, 0x70);
        mmio_write32(b + UARTCR, 0x301);
    }

    fn tx_ready(b: u64) -> bool {
        (mmio_read32(b + UARTFR) & (1 << 5)) == 0
    }

    pub fn putb(byte: u8) {
        let b = PL011_BASE;
        while !tx_ready(b) {
            core::hint::spin_loop();
        }
        mmio_write32(b + UARTDR, u32::from(byte));
    }

    pub fn puts(s: &str) {
        for c in s.bytes() {
            putb(c);
        }
    }

    pub fn hex_nibble(n: u8) {
        let d = if n < 10 { b'0' + n } else { b'a' + (n - 10) };
        putb(d);
    }

    pub fn put_u64_decimal(mut n: u64) {
        if n == 0 {
            putb(b'0');
            return;
        }
        let mut tmp = [0u8; 20];
        let mut i = tmp.len();
        while n > 0 {
            i -= 1;
            tmp[i] = b'0' + (n % 10) as u8;
            n /= 10;
        }
        for b in &tmp[i..] {
            putb(*b);
        }
    }
}

/// Banner / demo output (sched threads call into here).
pub(crate) fn uart_puts(s: &str) {
    uart::puts(s);
}

pub(crate) fn uart_put_u64(n: u64) {
    uart::put_u64_decimal(n);
}

mod timer {
    use core::arch::asm;

    const TICKS: u32 = 0x10_000;

    /// Single periodic rearms (`CNTP_TVAL_EL0`); used from init and from the IRQ path.
    pub fn rearm_periodic() {
        let ticks = u64::from(TICKS);
        unsafe {
            asm!(
                "msr CNTP_CTL_EL0, xzr",
                "msr CNTP_TVAL_EL0, {ticks}",
                "mov w0, #1",
                "msr CNTP_CTL_EL0, x0",
                ticks = in(reg) ticks,
                options(nostack),
            );
        }
    }
}

mod gic {
    use super::{
        GICD_BASE, GICR_BASE, GICR_SGI_OFFSET, PPI_ARCH_TIMER, asm, mmio_read32, mmio_write32,
    };

    fn sgi_frame(cpu: u64) -> u64 {
        GICR_BASE + cpu * 0x2_0000 + GICR_SGI_OFFSET
    }

    pub fn init() {
        /*
         * Distributor: ARE_NS + EnableGrp1NS — timer PPI is non-secure Group 1.
         * (Bit 1 is EnableGrp1S; bit 2 is EnableGrp1NS — see ARM IHI0069 GICD_CTLR.)
         */
        mmio_write32(GICD_BASE, (1 << 5) | (1 << 2) | (1 << 0));
        while mmio_read32(GICD_BASE) & (1 << 31) != 0 {
            core::hint::spin_loop();
        }

        let sgi = sgi_frame(0);
        /* Mark SGIs/PPIs as Group 1 (NS). */
        mmio_write32(sgi + 0x080, u32::MAX);

        /* GICR IPRIORITYR words @ +0x400: four 8-bit priorities per aligned u32 (ARM IHI0069). */
        let slot = u64::from(PPI_ARCH_TIMER);
        let pri_reg = sgi + 0x400 + (slot / 4) * 4;
        let shift = ((slot % 4) * 8) as u32;
        let mut w = mmio_read32(pri_reg);
        w &= !(0xff << shift);
        /* Low numeric priority = high urgency; 0x10 leaves headroom below PMR 0xff. */
        w |= 0x10 << shift;
        mmio_write32(pri_reg, w);

        mmio_write32(sgi + 0x100, 1u32 << PPI_ARCH_TIMER);
        /* PPI 16–31: two bits per INTID — 0 = level-sensitive (arch timer); reset may be edge. */
        mmio_write32(sgi + 0xC04, 0);

        unsafe {
            let mut ctlr: u64;
            asm!("mrs {0}, ICC_CTLR_EL1", out(reg) ctlr, options(nomem, nostack));
            ctlr |= 1 << 1;
            asm!("msr ICC_CTLR_EL1, {0}", in(reg) ctlr, options(nomem, nostack));

            asm!("msr ICC_SRE_EL1, {0}", in(reg) 7u64, options(nomem, nostack));
            asm!("msr ICC_PMR_EL1, {0}", in(reg) 0xffu64, options(nomem, nostack));
            asm!("msr ICC_BPR1_EL1, {0}", in(reg) 0u64, options(nomem, nostack));
            asm!("msr ICC_IGRPEN1_EL1, {0}", in(reg) 1u64, options(nomem, nostack));
            asm!("msr ICC_IGRPEN0_EL1, {0}", in(reg) 1u64, options(nomem, nostack));
            asm!("isb", options(nomem, nostack));
        }
    }

    #[inline]
    pub fn iar1() -> u32 {
        let v: u64;
        unsafe {
            asm!("mrs {0}, ICC_IAR1_EL1", out(reg) v, options(nomem, nostack));
        }
        (v & 0xFFFF_FFFF) as u32
    }

    #[inline]
    pub fn eoir1(id: u32) {
        let id64 = u64::from(id);
        unsafe {
            asm!("msr ICC_EOIR1_EL1, {0}", in(reg) id64, options(nomem, nostack));
        }
    }

    #[inline]
    pub fn dir(id: u32) {
        let id64 = u64::from(id);
        unsafe {
            asm!("msr ICC_DIR_EL1, {0}", in(reg) id64, options(nomem, nostack));
        }
    }
}

/// GIC ACK/EOI + arch-timer rearm + scheduler tick (no UART in the IRQ path).
#[unsafe(no_mangle)]
pub extern "C" fn irq_dispatch_rust(_frame: *mut El1IrqFrame) {
    unsafe { sched::clear_irq_switch_request() };
    let iar = gic::iar1();
    let id = iar & 0x00FF_FFFF;
    if id == 1023 {
        unsafe { sched::clear_irq_switch_request() };
        return;
    }
    if id == PPI_ARCH_TIMER {
        timer::rearm_periodic();
        unsafe { sched::on_timer_tick() };
    }
    gic::eoir1(id);
    gic::dir(id);
}

const ESR_EC_SVC_A64: u64 = 0x15;

/// EL1 SVC demux: `svc #0` yield, `svc #1` sleep-until (`x0` = deadline ns), `svc #2` TCG timer poll (rearm + tick).
#[unsafe(no_mangle)]
pub extern "C" fn sync_dispatch_rust(frame: *mut El1IrqFrame) {
    unsafe { sched::clear_irq_switch_request() };
    let esr: u64;
    unsafe {
        asm!("mrs {0}, ESR_EL1", out(reg) esr, options(nomem, nostack));
    }
    let ec = (esr >> 26) & 0x3f;
    if ec != ESR_EC_SVC_A64 {
        loop {
            unsafe {
                asm!("wfi", options(nomem, nostack));
            }
        }
    }
    let imm = esr & 0xffff;
    unsafe {
        match imm {
            0 => sched::yield_current(frame),
            1 => {
                let deadline = (*frame).gpr[0];
                sched::sleep_until_current(frame, deadline);
            }
            2 => {
                /* QEMU TCG: ISTATUS may assert without IRQ/FIQ; idle mirrors the old CNTP poll path. */
                timer::rearm_periodic();
                sched::on_timer_tick();
            }
            _ => {}
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn kernel_rust_entry(dtb: *const u8) -> ! {
    let vbar = addr_of!(vectors) as u64;
    unsafe {
        asm!("msr VBAR_EL1, {0}", in(reg) vbar, options(nomem, nostack));
        asm!("isb", options(nomem, nostack));
    }

    uart::init();

    let mut boot_buf = [0u8; 512];
    let bootargs = match unsafe { copy_chosen_bootargs(dtb, &mut boot_buf) } {
        Some(n) => &boot_buf[..n],
        None => {
            uart::puts("bootargs: FDT read failed\n");
            &[]
        }
    };
    let parsed = parse_boot_mode_from_bootargs(bootargs);
    if let Some(d) = parsed.diagnostic() {
        uart::puts(d);
    }
    let boot_mode = parsed.mode();
    set_kernel_boot_mode(boot_mode);

    uart::puts("temporis stage0: boot OK\n");
    uart::puts("temporis stage0: Board: ");
    uart::puts(env!("RTOS_BOARD"));
    uart::puts("\ntemporis stage0: CPU: ");
    uart::puts(env!("RTOS_CPU"));
    uart::puts(" (rustc target ");
    uart::puts(env!("RTOS_RUST_TARGET"));
    uart::puts(")\n");

    let current_el: u64;
    unsafe {
        asm!("mrs {0}, CurrentEL", out(reg) current_el, options(nomem, nostack));
    }
    let el = (current_el >> 2) & 3;
    uart::puts("temporis stage0: CurrentEL=");
    uart::hex_nibble(el as u8);
    uart::puts(" (expect 1 == EL1)\n");

    if boot_mode == BootMode::Regular {
        uart::puts(NUCLEUS_PARATUS_ASCII);
    }

    gic::init();
    timer::rearm_periodic();
    unsafe { sched::init(boot_mode) };
    unsafe {
        /* Kernel stack must use SP_EL1 for IRQ SPx vectors (offset 0x280). */
        asm!("msr SPSel, #1", options(nomem, nostack));
        asm!("isb", options(nomem, nostack));
        /* Unmask IRQ + FIQ (see FIQ vector at VBAR+0x300). */
        asm!("msr DAIFClr, #3", options(nomem, nostack));
        asm!("isb", options(nomem, nostack));
    }

    idle_thread_main();
}

/// Thread 0 body: drive scheduler ticks via `svc #2` so we always have a real EL1 sync frame for `switch_context` (TCG may not deliver timer IRQ/ISTATUS reliably).
fn idle_thread_main() -> ! {
    let mut n: u64 = 0;
    let mut printed_ticks: u64 = 0;
    loop {
        if kernel::kernel_boot_mode() == BootMode::TestTimer {
            let t = sched::timer_tick_count();
            while printed_ticks < t {
                uart::putb(b'.');
                printed_ticks += 1;
            }
        }
        /* Throttle: full `svc` every tick would melt the emulator; `rearm_periodic` keeps IRQs sane when they do fire. */
        n = n.wrapping_add(1);
        if n % 64 == 0 {
            unsafe {
                asm!("svc #2", options(nomem));
            }
        }
        let ctl: u64;
        unsafe {
            asm!("mrs {0}, CNTP_CTL_EL0", out(reg) ctl, options(nomem, nostack));
        }
        if (ctl & (1 << 2)) != 0 {
            unsafe {
                asm!("svc #2", options(nomem));
            }
        }
        core::hint::spin_loop();
    }
}
