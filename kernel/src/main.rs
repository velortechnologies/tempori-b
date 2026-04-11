#![no_std]
#![no_main]
#![cfg_attr(
    all(feature = "pi5-probe", rtos_board = "rpi5"),
    allow(dead_code, unused_imports)
)]

#[cfg(all(feature = "pi5-probe", rtos_board = "qemu_virt"))]
compile_error!("pi5-probe requires RTOS_BOARD=rpi5 (bare-metal PL011 probe, not QEMU virt).");

mod asm;
mod sched;
mod time;

use core::arch::asm;
use core::mem::size_of;
use core::ptr::{addr_of, addr_of_mut, read_volatile, write_volatile};

use kernel::{
    BootMode, PL011_BASE, PPI_ARCH_TIMER, copy_chosen_bootargs, parse_boot_mode_from_bootargs,
    set_kernel_boot_mode,
};

#[cfg(rtos_board = "qemu_virt")]
use kernel::{GICD_BASE, GICR_BASE, GICR_SGI_OFFSET, UART_FBRD, UART_IBRD};

#[cfg(rtos_board = "rpi5")]
use kernel::{GICC_BASE, GICD_BASE};

/// Figlet `-f speed` "Nucleus paratus" from the forge scroll (`rtos/meetings/params` — Tabularium path; project **Temporis**), baked in at compile time.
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

#[allow(dead_code)] // PL011 helpers shared with `pi5-probe`; unused in default `rpi5` image.
mod uart {
    use super::{PL011_BASE, mmio_read32, mmio_write32};

    #[cfg(rtos_board = "qemu_virt")]
    use super::{UART_FBRD, UART_IBRD};

    #[cfg(rtos_board = "rpi5")]
    use core::sync::atomic::{AtomicU64, Ordering};

    #[cfg(rtos_board = "rpi5")]
    static PL011_MMIO_BASE: AtomicU64 = AtomicU64::new(0);

    #[cfg(rtos_board = "rpi5")]
    #[inline]
    fn pl011_base() -> u64 {
        let v = PL011_MMIO_BASE.load(Ordering::Relaxed);
        if v == 0 { PL011_BASE } else { v }
    }

    #[cfg(rtos_board = "qemu_virt")]
    #[inline]
    fn pl011_base() -> u64 {
        PL011_BASE
    }

    const UARTDR: u64 = 0x000;
    const UARTFR: u64 = 0x018;
    const UARTCR: u64 = 0x030;
    const UARTIBRD: u64 = 0x024;
    const UARTFBRD: u64 = 0x028;
    const UARTLCR_H: u64 = 0x02C;

    #[cfg(rtos_board = "qemu_virt")]
    pub fn init() {
        reinit_baud_divisors(UART_IBRD, UART_FBRD);
    }

    /// Pi 5: reserved hook for DT-derived PL011 base. **BSP `PL011_BASE` only** at boot — full FDT
    /// UART enumeration from the live firmware blob wedged the lab wire after `012!34` (2026-04).
    #[cfg(rtos_board = "rpi5")]
    pub fn init_from_dtb(_dtb: *const u8) {}

    /// Wait until TX FIFO is empty and the shift register is idle (PL011 `UARTFR`: TXFE=1, BUSY=0).
    /// Required before `UARTCR=0` in [`reinit_baud_divisors`]: `puts` only drains to the FIFO.
    ///
    /// Bails out after ~500 k iterations so a gated UART clock (UARTFR reads 0x00, TXFE never
    /// asserts) does not hang the probe loop. At 1 GHz that is ~500 µs — well over a full 16-byte
    /// FIFO drain at 115 200 baud (~1.4 ms worst-case when actually clocked).
    fn drain_tx() {
        let b = pl011_base();
        let mut iters: u32 = 0;
        loop {
            let fr = mmio_read32(b + UARTFR);
            if fr & 0x88 == 0x80 {
                break; // TXFE=1, BUSY=0 — line truly idle
            }
            iters = iters.wrapping_add(1);
            if iters >= 500_000 {
                break; // clock likely gated; give up rather than hang forever
            }
            core::hint::spin_loop();
        }
    }

    /// Read the divisors currently programmed by firmware (snapshot before any reinit).
    #[cfg(rtos_board = "rpi5")]
    pub fn read_divisors() -> (u32, u32) {
        let b = pl011_base();
        (mmio_read32(b + UARTIBRD), mmio_read32(b + UARTFBRD))
    }

    /// Same as [`reinit_baud_divisors`] but targets an explicit MMIO `base` address.
    /// Used to probe a DTB-derived UART base that differs from the compile-time [`PL011_BASE`].
    #[cfg(rtos_board = "rpi5")]
    pub(super) fn reinit_baud_divisors_at(base: u64, ibrd: u32, fbrd: u32) {
        drain_tx();
        mmio_write32(base + UARTCR, 0);
        mmio_write32(base + UARTIBRD, ibrd);
        mmio_write32(base + UARTFBRD, fbrd);
        mmio_write32(base + UARTLCR_H, 0x70);
        mmio_write32(base + UARTCR, 0x301);
    }

    /// Reprogram PL011 baud divisors (UART disabled briefly). Same line length / 8N1 as [`init`].
    pub(super) fn reinit_baud_divisors(ibrd: u32, fbrd: u32) {
        let b = pl011_base();
        drain_tx();
        mmio_write32(b + UARTCR, 0);
        mmio_write32(b + UARTIBRD, ibrd);
        mmio_write32(b + UARTFBRD, fbrd);
        mmio_write32(b + UARTLCR_H, 0x70);
        mmio_write32(b + UARTCR, 0x301);
    }

    fn tx_ready(b: u64) -> bool {
        (mmio_read32(b + UARTFR) & (1 << 5)) == 0
    }

    /// PL011 text: Unix LF → CRLF for dumb serial hosts; leaves existing `\r\n` as-is.
    fn puts_crlf(mut emit: impl FnMut(u8), s: &str) {
        let mut prev_was_cr = false;
        for c in s.bytes() {
            if c == b'\n' && !prev_was_cr {
                emit(b'\r');
            }
            emit(c);
            prev_was_cr = c == b'\r';
        }
    }

    #[cfg(rtos_board = "rpi5")]
    pub(super) fn putb_at(base: u64, byte: u8) {
        while !tx_ready(base) {
            core::hint::spin_loop();
        }
        mmio_write32(base + UARTDR, u32::from(byte));
    }

    #[cfg(rtos_board = "rpi5")]
    pub(super) fn puts_at(base: u64, s: &str) {
        puts_crlf(|b| putb_at(base, b), s);
    }

    pub fn putb(byte: u8) {
        let b = pl011_base();
        while !tx_ready(b) {
            core::hint::spin_loop();
        }
        mmio_write32(b + UARTDR, u32::from(byte));
    }

    pub fn puts(s: &str) {
        puts_crlf(|b| putb(b), s);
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

    /// PL011 `UARTFR` / `UARTIBRD` at `peek_base`, line emitted on the BSP UART (GPIO14/15 wire).
    #[cfg(rtos_board = "rpi5")]
    pub(super) fn puts_mmio_peek_pl011_line(peek_base: u64) {
        let wire = pl011_base();
        let fr = mmio_read32(peek_base + UARTFR);
        let ibrd = mmio_read32(peek_base + UARTIBRD);
        puts("temporis pi5 probe: mmiopeek base=");
        put_u64_hex_at(wire, peek_base);
        puts(" FR=");
        put_u32_hex_at(wire, fr);
        puts(" IBRD=");
        put_u64_decimal(u64::from(ibrd));
        puts("\r\n");
    }

    #[cfg(rtos_board = "rpi5")]
    fn put_u32_hex_at(base: u64, val: u32) {
        putb_at(base, b'0');
        putb_at(base, b'x');
        for s in (0..8).rev() {
            let n = ((val >> (s * 4)) & 0xf) as u8;
            putb_at(base, if n < 10 { b'0' + n } else { b'a' + (n - 10) });
        }
    }

    #[cfg(rtos_board = "rpi5")]
    pub(super) fn put_u64_hex_at(base: u64, mut n: u64) {
        putb_at(base, b'0');
        putb_at(base, b'x');
        let mut buf = [0u8; 16];
        let mut i = buf.len();
        if n == 0 {
            putb_at(base, b'0');
            return;
        }
        while n > 0 {
            i -= 1;
            let d = (n & 0xf) as u8;
            buf[i] = if d < 10 { b'0' + d } else { b'a' + (d - 10) };
            n >>= 4;
        }
        for &b in &buf[i..] {
            putb_at(base, b);
        }
    }

    #[cfg(rtos_board = "rpi5")]
    pub(super) fn put_u64_decimal_at(base: u64, mut n: u64) {
        if n == 0 {
            putb_at(base, b'0');
            return;
        }
        let mut tmp = [0u8; 20];
        let mut i = tmp.len();
        while n > 0 {
            i -= 1;
            tmp[i] = b'0' + (n % 10) as u8;
            n /= 10;
        }
        for &b in &tmp[i..] {
            putb_at(base, b);
        }
    }

    #[cfg(rtos_board = "rpi5")]
    pub(super) fn read_divisors_at(base: u64) -> (u32, u32) {
        (mmio_read32(base + UARTIBRD), mmio_read32(base + UARTFBRD))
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

#[cfg(rtos_board = "qemu_virt")]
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
        let shift = u32::try_from((slot % 4) * 8).unwrap_or(0);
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

/// Pi 5 **GIC-400** MMIO (distributor + legacy CPU interface), not GICv3 `ICC_*` sysregs.
#[cfg(rtos_board = "rpi5")]
mod gic {
    use super::{GICC_BASE, GICD_BASE, PPI_ARCH_TIMER, mmio_read32, mmio_write32};

    const GICD_CTLR: u64 = GICD_BASE;
    const GICD_IGROUPR0: u64 = GICD_BASE + 0x080;
    const GICD_ISENABLER0: u64 = GICD_BASE + 0x100;
    const GICD_ICENABLER0: u64 = GICD_BASE + 0x180;
    const GICD_IPRIORITYR: u64 = GICD_BASE + 0x400;

    const GICC_CTLR: u64 = GICC_BASE;
    const GICC_PMR: u64 = GICC_BASE + 0x04;
    const GICC_BPR: u64 = GICC_BASE + 0x08;
    const GICC_IAR: u64 = GICC_BASE + 0x0C;
    const GICC_EOIR: u64 = GICC_BASE + 0x10;

    pub fn init() {
        mmio_write32(GICD_CTLR, 0);
        mmio_write32(GICD_ICENABLER0, 0xffff_ffff);
        mmio_write32(GICD_IGROUPR0, 0xffff_ffff);
        for i in 0..8u64 {
            mmio_write32(GICD_IPRIORITYR + i * 4, 0xa0a0_a0a0);
        }
        mmio_write32(GICD_ISENABLER0, 1u32 << PPI_ARCH_TIMER);
        mmio_write32(GICD_CTLR, 3);

        mmio_write32(GICC_PMR, 0xff);
        mmio_write32(GICC_BPR, 0);
        mmio_write32(GICC_CTLR, 3);
    }

    #[inline]
    pub fn iar1() -> u32 {
        mmio_read32(GICC_IAR)
    }

    #[inline]
    pub fn eoir1(id: u32) {
        mmio_write32(GICC_EOIR, id);
    }

    #[inline]
    pub fn dir(_id: u32) {}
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
#[allow(clippy::not_unsafe_ptr_arg_deref)]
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

#[allow(clippy::not_unsafe_ptr_arg_deref)]
#[unsafe(no_mangle)]
pub extern "C" fn kernel_rust_entry(dtb: *const u8) -> ! {
    let vbar = addr_of!(vectors) as u64;
    unsafe {
        asm!("msr VBAR_EL1, {0}", in(reg) vbar, options(nomem, nostack));
        asm!("isb", options(nomem, nostack));
    }

    #[cfg(all(feature = "pi5-probe", rtos_board = "rpi5"))]
    pi5_serial_probe_loop(dtb);

    #[cfg(not(all(feature = "pi5-probe", rtos_board = "rpi5")))]
    {
        #[cfg(rtos_board = "rpi5")]
        uart::init_from_dtb(dtb);
        #[cfg(rtos_board = "qemu_virt")]
        uart::init();
    }

    #[cfg(not(all(feature = "pi5-probe", rtos_board = "rpi5")))]
    {
        let mut boot_buf = [0u8; 512];
        let bootargs = if let Some(n) = unsafe { copy_chosen_bootargs(dtb, &mut boot_buf) } {
            &boot_buf[..n]
        } else {
            uart::puts("bootargs: FDT read failed\n");
            &[]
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
        }
        #[cfg(any(rtos_board = "qemu_virt", rtos_board = "rpi5"))]
        unsafe {
            /* Unmask IRQ + FIQ (see FIQ vector at VBAR+0x300). */
            asm!("msr DAIFClr, #3", options(nomem, nostack));
            asm!("isb", options(nomem, nostack));
        }

        idle_thread_main();
    }
}

/// UART-only bring-up loop: no scheduler or GIC — `pi-3` DT UART list first; **BSP PL011** if enumeration is empty (Pi DT `reg` vs parser gap).
#[cfg(all(feature = "pi5-probe", rtos_board = "rpi5"))]
fn pi5_serial_probe_loop(dtb: *const u8) -> ! {
    use kernel::{
        UART_FBRD, UART_FBRD_CLOCK48, UART_FBRD_CLOCK50, UART_IBRD, UART_IBRD_CLOCK48,
        UART_IBRD_CLOCK50, UartCandidate, enumerate_uart_probe_targets_dtb,
        pi5_probe_pl011_fallback_candidate, pl011_divisors_115200,
    };

    const MAX: usize = 16;
    let mut cands: [UartCandidate; MAX] = core::array::from_fn(|_| UartCandidate::default());

    loop {
        let n = if let Some(n) = unsafe { enumerate_uart_probe_targets_dtb(dtb, &mut cands) }
            && n > 0
        {
            n
        } else {
            cands[0] = pi5_probe_pl011_fallback_candidate();
            1
        };

        for i in 0..n {
            let c = &cands[i];
            let base = c.base();
            uart::puts_mmio_peek_pl011_line(base);
            uart::puts_at(base, "temporis pi5 probe: uart label=");
            let lab = c.label_bytes();
            let label_str = core::str::from_utf8(lab).unwrap_or("non-utf8");
            uart::puts_at(base, label_str);
            uart::puts_at(base, " base=");
            uart::put_u64_hex_at(base, base);
            uart::puts_at(base, " dt_clk_hz=");
            match c.clock_hz() {
                Some(hz) => uart::put_u64_decimal_at(base, u64::from(hz)),
                None => uart::puts_at(base, "none"),
            }
            uart::puts_at(base, "\r\n");

            let (snap_ibrd, snap_fbrd) = uart::read_divisors_at(base);

            struct Try {
                tag: &'static str,
                ibrd: u32,
                fbrd: u32,
            }

            let fw = Try {
                tag: "fw-snap",
                ibrd: snap_ibrd,
                fbrd: snap_fbrd,
            };
            let dt9216 = Try {
                tag: "dt-9216k",
                ibrd: UART_IBRD,
                fbrd: UART_FBRD,
            };
            let g48 = Try {
                tag: "guess-48m",
                ibrd: UART_IBRD_CLOCK48,
                fbrd: UART_FBRD_CLOCK48,
            };
            let g50 = Try {
                tag: "guess-50m",
                ibrd: UART_IBRD_CLOCK50,
                fbrd: UART_FBRD_CLOCK50,
            };

            let run_try = |tr: &Try| {
                uart::puts_at(base, "temporis pi5 probe: try=");
                uart::puts_at(base, tr.tag);
                uart::puts_at(base, " ibrd=");
                uart::put_u64_decimal_at(base, u64::from(tr.ibrd));
                uart::puts_at(base, " fbrd=");
                uart::put_u64_decimal_at(base, u64::from(tr.fbrd));
                uart::puts_at(base, "\r\n");
                uart::reinit_baud_divisors_at(base, tr.ibrd, tr.fbrd);
                uart::puts_at(base, "temporis pi5 probe: alive ");
                uart::puts_at(base, tr.tag);
                uart::puts_at(base, "\r\n");
            };

            if let Some(clk) = c.clock_hz() {
                let (ci, cf) = pl011_divisors_115200(clk);
                let dt_clk = Try {
                    tag: "dt-clk",
                    ibrd: ci,
                    fbrd: cf,
                };
                for tr in &[fw, dt_clk, dt9216, g48, g50] {
                    run_try(tr);
                }
            } else {
                for tr in &[fw, dt9216, g48, g50] {
                    run_try(tr);
                }
            }
        }

        for _ in 0..12_000_000u32 {
            core::hint::spin_loop();
        }
    }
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
        if n.is_multiple_of(64) {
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
