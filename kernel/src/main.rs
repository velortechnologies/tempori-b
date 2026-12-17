#![no_std]
#![no_main]
#![cfg_attr(feature = "pi5-probe", allow(dead_code, unused_imports))]

#[cfg(all(feature = "pi5-probe", not(board = "rpi5")))]
compile_error!("pi5-probe requires RTOS_BOARD=rpi5 (bare-metal PL011 probe, not QEMU virt).");

extern crate alloc;
mod arch_timer;
mod asm;
#[cfg(all(board = "odroid_n2", feature = "smp"))]
#[path = "hal/odroid_n2/smp.rs"]
mod board_smp;
#[cfg(any(board = "qemu_virt", board = "rpi4"))]
mod el0;
#[cfg(feature = "rt-bench")]
mod hard_realtime;
mod heap;
mod intr_count;
mod irq_latency;
mod logging;
mod native;
#[cfg(any(board = "qemu_virt", board = "rpi4"))]
mod ram;
mod sched;
#[cfg(all(any(board = "qemu_virt", board = "rpi4"), feature = "smp"))]
mod secondary;
#[cfg(board = "qemu_virt")]
mod smp;
mod time;

use core::arch::asm;
use core::mem::size_of;
use core::ptr::{addr_of, addr_of_mut};

use kernel::{
    BootMode, PPI_ARCH_TIMER, copy_chosen_bootargs, parse_boot_mode_from_bootargs,
    set_kernel_boot_mode,
};

/// Figlet `-f speed` "Nucleus paratus" from the forge scroll (`rtos/meetings/params` — Tabularium path; project **Temporis**), baked in at compile time.
const NUCLEUS_PARATUS_ASCII: &str = include_str!("../res/nucleus_banner.txt");

/// EL1 IRQ stack frame built in `vectors.s` (`sub sp, #272`): GPRs `x0..=x30`, `ELR_EL1`, `SPSR_EL1`, then SP_EL0.
#[repr(C)]
pub struct El1IrqFrame {
    pub(crate) gpr: [u64; 31],
    pub(crate) elr_el1: u64,
    pub(crate) spsr_el1: u64,
    pub(crate) sp_el0: u64,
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

/// GIC ACK/EOI + arch-timer rearm + scheduler tick (no UART in the IRQ path).
#[unsafe(no_mangle)]
pub extern "C" fn irq_dispatch_rust(_frame: *mut El1IrqFrame) {
    unsafe { sched::clear_irq_switch_request() };
    #[cfg(all(any(board = "qemu_virt", board = "rpi4"), feature = "smp"))]
    let irq_start = secondary::stats::ticks();
    let iar = kernel::bsp::gic::iar1();
    #[cfg(board = "rpi4")]
    let id = iar & 1023;
    #[cfg(not(board = "rpi4"))]
    let id = iar & 0xffffff;
    #[cfg(all(board = "qemu_virt", feature = "smp"))]
    let device_irq = id == kernel::bsp::gic::uart1::IRQ || id == kernel::bsp::gic::virtio0::IRQ;
    #[cfg(all(board = "rpi4", feature = "smp"))]
    let device_irq = secondary::dynamic::header::lines::interrupt(id);
    #[cfg(all(any(board = "qemu_virt", board = "rpi4"), feature = "smp"))]
    let _irq = secondary::stats::Interrupt::start(irq_start, id);
    if id == 1023 {
        unsafe { sched::clear_irq_switch_request() };
        return;
    }
    #[cfg(all(any(board = "qemu_virt", board = "rpi4"), feature = "smp"))]
    #[cfg(board = "qemu_virt")]
    if id == kernel::bsp::gic::virtio0::IRQ {
        secondary::dynamic::virtio::interrupt();
    }
    #[cfg(all(any(board = "qemu_virt", board = "rpi4"), feature = "smp"))]
    #[cfg(board = "qemu_virt")]
    if id == kernel::bsp::gic::uart1::IRQ {
        secondary::dynamic::driver::interrupt();
    }
    #[cfg(all(any(board = "qemu_virt", board = "rpi4"), feature = "smp"))]
    if unsafe { (*_frame).spsr_el1 } & 15 == 0
        && (id == PPI_ARCH_TIMER || id == kernel::bsp::gic::MAIL_SGI || device_irq)
    {
        secondary::kill_on_irq(unsafe { &mut *_frame });
    }
    #[cfg(all(any(board = "qemu_virt", board = "rpi4"), feature = "smp"))]
    if secondary::dynamic::active()
        && (id == PPI_ARCH_TIMER || id == kernel::bsp::gic::MAIL_SGI || device_irq)
    {
        if id == PPI_ARCH_TIMER {
            secondary::dynamic::timer_irq()
        }
        unsafe { secondary::dynamic::dispatch(false) };
        kernel::bsp::gic::eoir1(iar);
        kernel::bsp::gic::dir(id);
        return;
    }
    #[cfg(all(any(board = "qemu_virt", board = "rpi4"), feature = "smp"))]
    if id == kernel::bsp::gic::MAIL_SGI {
        secondary::on_mail();
    }
    if id == PPI_ARCH_TIMER {
        intr_count::note_arch_timer_interrupt();
        let mut irq_lat_active = false;
        let now_ns =
            if sched::cpu_id() == 0 && kernel::kernel_boot_mode() == BootMode::TestIrqLatency {
                let cval: u64;
                let pct: u64;
                unsafe {
                    asm!(
                        "mrs {cv}, CNTP_CVAL_EL0",
                        "mrs {pt}, CNTPCT_EL0",
                        cv = out(reg) cval,
                        pt = out(reg) pct,
                        options(nomem, nostack),
                    );
                }
                let n = crate::time::monotonic_ns();
                irq_lat_active = irq_latency::irq_begin_record(cval, pct, n);
                n
            } else {
                crate::time::monotonic_ns()
            };
        #[cfg(all(any(board = "qemu_virt", board = "rpi4"), feature = "smp"))]
        if unsafe { (*_frame).spsr_el1 } & 15 == 0 {
            secondary::note_user_tick();
        }
        unsafe { sched::on_timer_tick_with_now(now_ns) };
        arch_timer::rearm();
        if sched::cpu_id() == 0
            && kernel::kernel_boot_mode() == BootMode::TestIrqLatency
            && irq_lat_active
        {
            let exit_pct: u64;
            unsafe {
                asm!("mrs {0}, CNTPCT_EL0", out(reg) exit_pct, options(nomem, nostack));
            }
            irq_latency::irq_finish_record(exit_pct);
        }
    }
    kernel::bsp::gic::eoir1(iar);
    kernel::bsp::gic::dir(id);
}

const ESR_EC_SVC_A64: u64 = 0x15;

fn uart_hex_u64(label: &'static str, v: u64) {
    kernel::bsp::uart::puts(label);
    kernel::bsp::uart::putb(b'0');
    kernel::bsp::uart::putb(b'x');
    for s in (0..16).rev() {
        let n = ((v >> (s * 4)) & 0xf) as u8;
        kernel::bsp::uart::hex_nibble(n);
    }
}

/// Log then park: non-SVC EL1 sync used to spin on `wfi` with **zero** UART — Pi5 looked “hung after ready”.
const ESR_EC_IABORT_CUR: u64 = 0x21;
const ESR_EC_DABORT_CUR: u64 = 0x24;
/// QEMU `virt` + cortex-a72 sometimes presents this EC for the same EL1 load abort path.
const ESR_EC_DABORT_LOWER: u64 = 0x25;

fn sync_abort_ec_name(ec: u64) -> &'static str {
    match ec {
        ESR_EC_SVC_A64 => "SVC AArch64",
        ESR_EC_IABORT_CUR => "Instruction Abort (current EL)",
        ESR_EC_DABORT_CUR => "Data Abort (current EL)",
        ESR_EC_DABORT_LOWER => "Data Abort (lower EL / EC variant)",
        _ => "EL1 sync (see ESR.EC)",
    }
}

fn dfsc_name(dfsc: u64) -> &'static str {
    match dfsc {
        0x00 | 0x01 | 0x03 => "Address size fault",
        0x04..=0x07 => "Translation fault",
        0x09 | 0x0b | 0x0d | 0x0f => "Access flag fault",
        0x0c => "Alignment fault",
        0x10..=0x13 | 0x14..=0x17 | 0x18..=0x1b | 0x1c..=0x1f => "Permission fault",
        _ => "DFSC (ARM DDI0487)",
    }
}

fn report_el1_sync_abort(esr: u64, ec: u64) {
    let elr: u64;
    let far: u64;
    unsafe {
        asm!("mrs {0}, ELR_EL1", out(reg) elr, options(nomem, nostack));
        asm!("mrs {0}, FAR_EL1", out(reg) far, options(nomem, nostack));
    }
    kernel::bsp::uart::puts("temporis stage0: EL1 sync fault (see ipc-pi5 / Ferrum)\n");
    kernel::bsp::uart::puts(" ec=0x");
    kernel::bsp::uart::hex_nibble((ec >> 4) as u8);
    kernel::bsp::uart::hex_nibble((ec & 0xf) as u8);
    kernel::bsp::uart::puts(" (");
    kernel::bsp::uart::puts(sync_abort_ec_name(ec));
    kernel::bsp::uart::puts(")\n");
    uart_hex_u64(" esr=", esr);
    uart_hex_u64(" elr=", elr);
    uart_hex_u64(" far=", far);
    if ec == ESR_EC_DABORT_CUR || ec == ESR_EC_DABORT_LOWER || ec == ESR_EC_IABORT_CUR {
        let iss = esr & 0x01ff_ffff;
        let dfsc = iss & 0x3f;
        kernel::bsp::uart::puts(" iss=");
        uart_hex_u64("", iss);
        kernel::bsp::uart::puts(" dfsc=");
        kernel::bsp::uart::hex_nibble((dfsc >> 4) as u8);
        kernel::bsp::uart::hex_nibble((dfsc & 0xf) as u8);
        kernel::bsp::uart::puts(" (");
        kernel::bsp::uart::puts(dfsc_name(dfsc));
        kernel::bsp::uart::puts(")\n");
    } else {
        kernel::bsp::uart::puts("\n");
    }
    loop {
        unsafe {
            asm!("wfi", options(nomem, nostack));
        }
    }
}

/// EL1 SVC demux: `svc #26, x8=0` yield, `svc #26, x8=1` sleep-until (`x0` = deadline ns), `svc #26, x8=2` TCG timer poll (rearm + tick).
#[allow(clippy::not_unsafe_ptr_arg_deref)]
#[unsafe(no_mangle)]
pub extern "C" fn sync_dispatch_rust(frame: *mut El1IrqFrame) {
    unsafe { sched::clear_irq_switch_request() };
    let esr: u64;
    unsafe {
        asm!("mrs {0}, ESR_EL1", out(reg) esr, options(nomem, nostack));
    }
    let ec = (esr >> 26) & 0x3f;
    if ec == ESR_EC_SVC_A64 {
        let imm = esr & 0xffff;
        unsafe {
            if imm != native::GATE
                || (sched::cpu_id() != 0 && matches!((*frame).gpr[8], native::SEND | native::RECV))
            {
                (*frame).gpr[0] = native::ENOSYS;
                return;
            }
            match (*frame).gpr[8] {
                native::YIELD => {
                    #[cfg(all(any(board = "qemu_virt", board = "rpi4"), feature = "smp"))]
                    if secondary::dynamic::active() {
                        secondary::dynamic::dispatch(true);
                        return;
                    }
                    sched::yield_current(frame);
                    if sched::cpu_id() != 0 {
                        arch_timer::rearm();
                    }
                }
                native::SLEEP => {
                    let deadline = (*frame).gpr[0];
                    sched::sleep_until_current(frame, deadline);
                }
                native::POLL => {
                    /* QEMU TCG: ISTATUS may assert without IRQ/FIQ; idle mirrors the old CNTP poll path.
                     * RT-3: `mode=test-irq-latency` mirrors the IRQ stamp sequence here when that mode is active
                     * (QEMU `virt` keeps idle `svc #26, x8=2`; Pi 5 omits idle `svc #26, x8=2` for that mode — PPI-only there).
                     */
                    let now_ns = crate::time::monotonic_ns();
                    let mut irq_lat_active = false;
                    if sched::cpu_id() == 0
                        && kernel::kernel_boot_mode() == BootMode::TestIrqLatency
                    {
                        let cval: u64;
                        let pct: u64;
                        asm!(
                            "mrs {cv}, CNTP_CVAL_EL0",
                            "mrs {pt}, CNTPCT_EL0",
                            cv = out(reg) cval,
                            pt = out(reg) pct,
                            options(nomem, nostack),
                        );
                        irq_lat_active = irq_latency::irq_begin_record(cval, pct, now_ns);
                    }
                    sched::on_timer_tick_with_now(now_ns);
                    arch_timer::rearm();
                    if sched::cpu_id() == 0
                        && kernel::kernel_boot_mode() == BootMode::TestIrqLatency
                        && irq_lat_active
                    {
                        let exit_pct: u64;
                        asm!("mrs {0}, CNTPCT_EL0", out(reg) exit_pct, options(nomem, nostack));
                        irq_latency::irq_finish_record(exit_pct);
                    }
                }
                #[cfg(all(any(board = "qemu_virt", board = "rpi4"), feature = "smp"))]
                native::mail::SEND
                | native::mail::RECV
                | native::mail::WAIT
                | native::mail::WAIT_TASK => {
                    (*frame).gpr[0] = secondary::mail_call(frame)
                        .err()
                        .map_or(0, kernel::ipc::IpcError::to_syscall_u64);
                }
                native::SEND => {
                    let ptr = (*frame).gpr[0] as *const kernel::ipc::Message;
                    let cur = sched::ipc_current_task();
                    (*frame).gpr[0] = kernel::ipc::syscall_send(cur, ptr);
                }
                native::RECV => {
                    let ptr = (*frame).gpr[0] as *mut kernel::ipc::Message;
                    let from_raw64 = (*frame).gpr[1];
                    let Ok(from_raw) = u16::try_from(from_raw64) else {
                        (*frame).gpr[0] = kernel::ipc::IpcError::NoSuchTask.to_syscall_u64();
                        return;
                    };
                    let Some(from) = kernel::ipc::TaskId::new(from_raw) else {
                        (*frame).gpr[0] = kernel::ipc::IpcError::NoSuchTask.to_syscall_u64();
                        return;
                    };
                    let cur = sched::ipc_current_task();
                    (*frame).gpr[0] = kernel::ipc::syscall_recv(cur, from, ptr);
                }
                _ => (*frame).gpr[0] = native::ENOSYS,
            }
        }
    } else if mmu_b_try_handle_user_data_abort(frame, esr, ec) {
    } else {
        report_el1_sync_abort(esr, ec);
    }
}

/// Stage-1B: deliberate user-window EL1 data abort in `mode=test-mmu-b` is skipped (`ELR+4`), not a kernel panic.
#[cfg(all(
    any(board = "qemu_virt", board = "rpi4"),
    target_os = "none",
    not(test)
))]
fn mmu_b_try_handle_user_data_abort(frame: *mut El1IrqFrame, esr: u64, ec: u64) -> bool {
    if kernel::kernel_boot_mode() != BootMode::TestMmuB {
        return false;
    }
    if ec != ESR_EC_DABORT_CUR && ec != ESR_EC_DABORT_LOWER {
        return false;
    }
    let far: u64;
    unsafe {
        asm!("mrs {0}, FAR_EL1", out(reg) far, options(nomem, nostack));
    }
    if !kernel::bsp::aspace::far_in_user_test_window(far) {
        return false;
    }
    let _ = esr;
    kernel::bsp::uart::puts("mmu-b: user-range data abort handled (elr+4, kernel survives)\n");
    unsafe {
        (*frame).elr_el1 = (*frame).elr_el1.wrapping_add(4);
    }
    true
}

#[cfg(not(all(
    any(board = "qemu_virt", board = "rpi4"),
    target_os = "none",
    not(test)
)))]
const fn mmu_b_try_handle_user_data_abort(_frame: *mut El1IrqFrame, _esr: u64, _ec: u64) -> bool {
    false
}

#[allow(clippy::not_unsafe_ptr_arg_deref)]
#[unsafe(no_mangle)]
pub extern "C" fn kernel_rust_entry(dtb: *const u8) -> ! {
    unsafe extern "C" {
        static __irq_stack_top: u8;
    }
    unsafe {
        sched::bind(0, addr_of!(__irq_stack_top) as usize);
    }
    let vbar = addr_of!(vectors) as u64;
    unsafe {
        asm!("msr VBAR_EL1, {0}", in(reg) vbar, options(nomem, nostack));
        asm!("isb", options(nomem, nostack));
    }

    #[cfg(feature = "pi5-probe")]
    pi5_serial_probe_loop(dtb);

    #[cfg(not(feature = "pi5-probe"))]
    {
        unsafe {
            /*
             * `bsp::init_mmu_el1_identity` → `bsp::qemu_virt::mmu`: `dsb sy`/`isb`, `TCR_EL1.EPD1`, `TTBR0`→L1, `tlbi vmalle1`,
             * then `SCTLR_EL1.M` (PC stays identity-mapped). PL011 is mapped as device memory before
             * `boot_init` touches DR/FR (`mmu-a` region table).
             */
            kernel::bsp::init_mmu_el1_identity();
        }
        kernel::bsp::uart::boot_init(dtb);
        #[cfg(any(board = "qemu_virt", board = "rpi4"))]
        unsafe {
            ram::init(dtb);
            ram::report();
        }
        #[cfg(any(board = "qemu_virt", board = "rpi4"))]
        kernel::bsp::uart::puts("temporis stage0: mmu-a: EL1 stage-1 MMU on (identity PA==VA)\n");

        let mut boot_buf = [0u8; 512];
        let bootargs = if let Some(n) = unsafe { copy_chosen_bootargs(dtb, &mut boot_buf) } {
            &boot_buf[..n]
        } else {
            kernel::bsp::uart::puts("bootargs: FDT read failed\n");
            &[]
        };
        #[cfg(any(board = "qemu_virt", board = "rpi4"))]
        let plan = kernel::topology::parse(bootargs).unwrap_or_else(|e| {
            kernel::bsp::uart::puts("smp: invalid topology: ");
            kernel::bsp::uart::puts(e);
            panic!("bad SMP configuration")
        });
        #[cfg(any(board = "qemu_virt", board = "rpi4"))]
        if bootargs
            .split(|b| b.is_ascii_whitespace() || *b == 0)
            .any(|s| s == b"mm=probe")
        {
            ram::probe();
        }
        #[cfg(any(board = "qemu_virt", board = "rpi4"))]
        #[cfg(board = "qemu_virt")]
        if plan.probe {
            smp::probe();
        }
        #[cfg(all(any(board = "qemu_virt", board = "rpi4"), not(feature = "smp")))]
        if plan.count > 1 {
            kernel::bsp::uart::puts("smp: requires --features smp\n");
            panic!()
        }
        let parsed = parse_boot_mode_from_bootargs(bootargs);
        if let Some(d) = parsed.diagnostic() {
            kernel::bsp::uart::puts(d);
        }
        #[cfg(all(board = "odroid_n2", feature = "smp"))]
        unsafe {
            board_smp::activate();
        }
        let boot_mode = parsed.mode();
        set_kernel_boot_mode(boot_mode);

        kernel::bsp::uart::puts("temporis stage0: boot OK\n");
        kernel::bsp::uart::puts("temporis stage0: Board: ");
        kernel::bsp::uart::puts(env!("RTOS_BOARD"));
        kernel::bsp::uart::puts("\ntemporis stage0: CPU: ");
        kernel::bsp::uart::puts(env!("RTOS_CPU"));
        kernel::bsp::uart::puts(" (rustc target ");
        kernel::bsp::uart::puts(env!("RTOS_RUST_TARGET"));
        kernel::bsp::uart::puts(")\n");

        let current_el: u64;
        unsafe {
            asm!("mrs {0}, CurrentEL", out(reg) current_el, options(nomem, nostack));
        }
        let el = (current_el >> 2) & 3;
        kernel::bsp::uart::puts("temporis stage0: CurrentEL=");
        kernel::bsp::uart::hex_nibble(el as u8);
        kernel::bsp::uart::puts(" (expect 1 == EL1)\n");

        if boot_mode == BootMode::TestMmuFault {
            kernel::bsp::uart::puts(
                "mmu-a: deliberate unmapped VA read (expect translation fault + DFSC)\n",
            );
            unsafe {
                core::ptr::read_volatile(0x5000_0000u64 as *const u64);
            }
            loop {
                unsafe {
                    asm!("wfi", options(nomem, nostack));
                }
            }
        }

        // Start secondary PEs before the synchronous shell blocks CPU0.
        // CPU0 keeps IRQs masked until its own scheduler is initialized.
        #[cfg(any(board = "qemu_virt", board = "rpi4"))]
        kernel::bsp::gic::init();
        #[cfg(any(board = "qemu_virt", board = "rpi4"))]
        if !plan.probe
            && bootargs
                .split(|b| b.is_ascii_whitespace() || *b == 0)
                .any(|s| s.starts_with(b"smp="))
        {
            kernel::bsp::uart::puts("smp: CPU0 shared online\n");
            #[cfg(feature = "smp")]
            {
                if plan.roles.contains(&kernel::topology::Role::Bare) {
                    assert!(boot_mode == BootMode::Regular);
                    unsafe {
                        kernel::usermode1::probe_usermode1_from_dtb(dtb, |_, fs| {
                            secondary::bare::prepare(&plan, bootargs, fs);
                        });
                    }
                }
                let mut users = bootargs
                    .split(|b| b.is_ascii_whitespace() || *b == 0)
                    .filter(|s| s.starts_with(b"user="));
                let user = users.next();
                assert!(users.next().is_none(), "only one user mode allowed");
                let jobs = bootargs
                    .split(|b| b.is_ascii_whitespace() || *b == 0)
                    .any(|s| s.starts_with(b"job=") || s.starts_with(b"dynroot="));
                if jobs
                    || matches!(
                        user,
                        Some(
                            b"user=pi"
                                | b"user=pi-fault"
                                | b"user=preempt"
                                | b"user=quad"
                                | b"user=local"
                                | b"user=gone"
                                | b"user=contract"
                                | b"user=donate"
                                | b"user=cycle"
                                | b"user=load"
                                | b"user=heap"
                                | b"user=proc"
                                | b"user=bird"
                                | b"user=dynamic"
                                | b"user=drivers"
                                | b"user=devfs"
                                | b"user=unified"
                                | b"user=net"
                                | b"user=nettest"
                                | b"user=aspace"
                                | b"user=caps"
                                | b"user=heap-fault"
                        )
                    )
                {
                    assert!((!jobs || user.is_none()) && boot_mode == BootMode::Regular);
                    unsafe {
                        kernel::usermode1::probe_usermode1_from_dtb(dtb, |_, fs| {
                            secondary::prepare_jobs(&plan, bootargs, user, fs);
                        });
                    }
                    assert!(secondary::has_jobs());
                }
                secondary::start(&plan);
            }
        }

        if boot_mode == BootMode::Regular {
            kernel::bsp::uart::puts(NUCLEUS_PARATUS_ASCII);
            unsafe {
                kernel::usermode1::probe_usermode1_from_dtb(dtb, |_image, _fs| {
                    #[cfg(any(board = "qemu_virt", board = "rpi4"))]
                    for token in bootargs.split(|b| b.is_ascii_whitespace() || *b == 0) {
                        let program = match token {
                            b"user=init" => Some(_image),
                            b"user=bsh" | b"user=devfs" | b"user=unified" => {
                                _fs.read(b"/bin/bsh").ok()
                            }
                            _ => continue,
                        };
                        if let Some(elf) = program {
                            el0::run(
                                elf,
                                _fs,
                                if token == b"user=bsh"
                                    || token == b"user=devfs"
                                    || token == b"user=unified"
                                {
                                    b"bsh"
                                } else {
                                    b"init"
                                },
                            );
                        } else {
                            kernel::bsp::uart::puts("el0: missing /bin/bsh\n");
                        }
                        break;
                    }
                });
            }
        }

        #[cfg(not(any(board = "qemu_virt", board = "rpi4")))]
        kernel::bsp::gic::init();
        #[cfg(any(board = "rpi4", board = "rpi5"))]
        kernel::bsp::gic::report_bringup_snapshot();
        unsafe { sched::init(boot_mode) };
        #[cfg(all(board = "odroid_n2", feature = "smp"))]
        if boot_mode == BootMode::TestScheduler {
            board_smp::start();
        }
        #[cfg(all(
            any(board = "qemu_virt", board = "rpi4"),
            target_os = "none",
            not(test)
        ))]
        if boot_mode == BootMode::TestMmuB {
            kernel::bsp::uart::puts(
                "temporis stage1: mmu-b: address spaces (see docs/stage-1b-aspace.md)\n",
            );
            unsafe { kernel::bsp::aspace::mmu_b_smoke() };
            kernel::bsp::uart::puts("mmu-b: smoke copy+user-window fault ok\n");
        }
        arch_timer::rearm();
        #[cfg(board = "rpi5")]
        arch_timer::uart_report_cntp_line(b"temporis stage0: arch-timer-post-rearm");
        logging::task_puts(kernel::ipc::TaskId::new(0).unwrap(), "ready\n");
        logging::enable_async_uart_queue();
        #[cfg(all(any(board = "qemu_virt", board = "rpi4"), feature = "smp"))]
        secondary::release_jobs();
        unsafe {
            /* Kernel stack must use SP_EL1 for IRQ SPx vectors (offset 0x280). */
            asm!("msr SPSel, #1", options(nomem, nostack));
            asm!("isb", options(nomem, nostack));
        }
        unsafe {
            /* Unmask IRQ + FIQ (see FIQ vector at VBAR+0x300). */
            asm!("msr DAIFClr, #3", options(nomem, nostack));
            asm!("isb", options(nomem, nostack));
        }

        idle_thread_main();
    }
}

/// UART-only bring-up loop: no scheduler or GIC — `pi-3` DT UART list first; **BSP PL011** if enumeration is empty (Pi DT `reg` vs parser gap).
#[cfg(feature = "pi5-probe")]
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
            kernel::bsp::uart::puts_mmio_peek_pl011_line(base);
            kernel::bsp::uart::puts_at(base, "temporis pi5 probe: uart label=");
            let lab = c.label_bytes();
            let label_str = core::str::from_utf8(lab).unwrap_or("non-utf8");
            kernel::bsp::uart::puts_at(base, label_str);
            kernel::bsp::uart::puts_at(base, " base=");
            kernel::bsp::uart::put_u64_hex_at(base, base);
            kernel::bsp::uart::puts_at(base, " dt_clk_hz=");
            match c.clock_hz() {
                Some(hz) => kernel::bsp::uart::put_u64_decimal_at(base, u64::from(hz)),
                None => kernel::bsp::uart::puts_at(base, "none"),
            }
            kernel::bsp::uart::puts_at(base, "\r\n");

            let (snap_ibrd, snap_fbrd) = kernel::bsp::uart::read_divisors_at(base);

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
                kernel::bsp::uart::puts_at(base, "temporis pi5 probe: try=");
                kernel::bsp::uart::puts_at(base, tr.tag);
                kernel::bsp::uart::puts_at(base, " ibrd=");
                kernel::bsp::uart::put_u64_decimal_at(base, u64::from(tr.ibrd));
                kernel::bsp::uart::puts_at(base, " fbrd=");
                kernel::bsp::uart::put_u64_decimal_at(base, u64::from(tr.fbrd));
                kernel::bsp::uart::puts_at(base, "\r\n");
                kernel::bsp::uart::reinit_baud_divisors_at(base, tr.ibrd, tr.fbrd);
                kernel::bsp::uart::puts_at(base, "temporis pi5 probe: alive ");
                kernel::bsp::uart::puts_at(base, tr.tag);
                kernel::bsp::uart::puts_at(base, "\r\n");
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

/// Pi RT measurement modes: timer ticks must not be driven through idle `svc #26, x8=2` (PPI-only path).
#[inline]
fn omit_idle_timer_poll_for_pi_rt_measurement() -> bool {
    if cfg!(board = "rpi4") || cfg!(all(board = "odroid_n2", feature = "smp")) {
        return true;
    }
    #[cfg(board = "rpi5")]
    {
        kernel::pi_rt_measurement_boot(kernel::kernel_boot_mode())
    }
    #[cfg(not(board = "rpi5"))]
    {
        false
    }
}

/// Thread 0 body: drive scheduler ticks via `svc #26, x8=2` so we always have a real EL1 sync frame for `switch_context` (TCG may not deliver timer IRQ/ISTATUS reliably).
/// Pi RT measurement modes (`kernel::pi_rt_measurement_boot`) omit these polls on **Pi 5** so timer work runs only through the PPI IRQ path; QEMU `virt` keeps them for TCG liveness.
fn idle_thread_main() -> ! {
    #[cfg(any(board = "qemu_virt", board = "rpi4"))]
    if kernel::kernel_boot_mode() == BootMode::Regular {
        loop {
            while logging::drain_uart_step() {}
            unsafe {
                asm!("wfi", options(nostack));
            }
        }
    }
    /* One cooperative tick before the idle throttle so thread 1/2 start without waiting for `n % stride`. */
    if !omit_idle_timer_poll_for_pi_rt_measurement() {
        crate::native::poll();
    }
    let mut n: u64 = 0;
    let mut printed_ticks: u64 = 0;
    loop {
        for _ in 0..32 {
            if !logging::drain_uart_step() {
                break;
            }
        }
        if kernel::kernel_boot_mode() == BootMode::TestTimer {
            let t = sched::timer_tick_count();
            while printed_ticks < t {
                kernel::bsp::uart::putb(b'.');
                printed_ticks += 1;
            }
        }
        /* Throttle: full `svc` every tick would melt the emulator; `arch_timer::rearm` keeps IRQs sane when they do fire. */
        n = n.wrapping_add(1);
        if !omit_idle_timer_poll_for_pi_rt_measurement() && n.is_multiple_of(64) {
            crate::native::poll();
        }
        let ctl: u64;
        unsafe {
            asm!("mrs {0}, CNTP_CTL_EL0", out(reg) ctl, options(nomem, nostack));
        }
        if !omit_idle_timer_poll_for_pi_rt_measurement() && (ctl & (1 << 2)) != 0 {
            crate::native::poll();
        }
        core::hint::spin_loop();
    }
}
