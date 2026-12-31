use super::*;
/// GIC ACK/EOI + arch-timer rearm + scheduler tick (no UART in the IRQ path).
#[unsafe(no_mangle)]
pub extern "C" fn irq_dispatch_rust(_frame: *mut El1IrqFrame) {
    unsafe { sched::clear_irq_switch_request() };
    #[cfg(all(
        any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
        feature = "smp"
    ))]
    let irq_start = primary::stats::ticks();
    let iar = kernel::bsp::gic::iar1();
    #[cfg(board = "rpi4")]
    let id = iar & 1023;
    #[cfg(not(board = "rpi4"))]
    let id = iar & 0xffffff;
    #[cfg(all(board = "qemu_virt", feature = "smp"))]
    let device_irq = id == kernel::bsp::gic::uart1::IRQ
        || id == kernel::bsp::gic::virtio0::IRQ
        || primary::dynamic::usb::owns(id);
    #[cfg(all(board = "rpi4", feature = "smp"))]
    let device_irq = primary::dynamic::header::lines::interrupt(id);
    #[cfg(all(board = "rpi_zero2w", feature = "smp"))]
    let device_irq = primary::dynamic::usb::owns(id);
    #[cfg(all(
        any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
        feature = "smp"
    ))]
    let _irq = primary::stats::Interrupt::start(irq_start, id);
    if id == 1023 {
        unsafe { sched::clear_irq_switch_request() };
        return;
    }
    #[cfg(all(
        any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
        feature = "smp"
    ))]
    #[cfg(board = "qemu_virt")]
    if id == kernel::bsp::gic::virtio0::IRQ {
        primary::dynamic::virtio::interrupt();
    }
    #[cfg(all(
        any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
        feature = "smp"
    ))]
    #[cfg(board = "qemu_virt")]
    if id == kernel::bsp::gic::uart1::IRQ {
        primary::dynamic::driver::interrupt();
    }
    #[cfg(all(any(board = "qemu_virt", board = "rpi_zero2w"), feature = "smp"))]
    if primary::dynamic::usb::owns(id) {
        primary::dynamic::usb::interrupt();
    }
    #[cfg(all(
        any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
        feature = "smp"
    ))]
    if unsafe { (*_frame).spsr_el1 } & 15 == 0
        && (id == PPI_ARCH_TIMER || id == kernel::bsp::gic::MAIL_SGI || device_irq)
    {
        primary::kill_on_irq(unsafe { &mut *_frame });
    }
    #[cfg(all(
        any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
        feature = "smp"
    ))]
    if primary::dynamic::active()
        && (id == PPI_ARCH_TIMER || id == kernel::bsp::gic::MAIL_SGI || device_irq)
    {
        if id == PPI_ARCH_TIMER {
            primary::dynamic::timer_irq()
        }
        unsafe { primary::dynamic::dispatch(false) };
        kernel::bsp::gic::eoir1(iar);
        kernel::bsp::gic::dir(id);
        return;
    }
    #[cfg(all(
        any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
        feature = "smp"
    ))]
    if id == kernel::bsp::gic::MAIL_SGI {
        primary::on_mail();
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
        #[cfg(all(
            any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
            feature = "smp"
        ))]
        if unsafe { (*_frame).spsr_el1 } & 15 == 0 {
            primary::note_user_tick();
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
#[deny(unreachable_patterns)]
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
                    #[cfg(all(
                        any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
                        feature = "smp"
                    ))]
                    if primary::dynamic::active() {
                        primary::dynamic::dispatch(true);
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
                #[cfg(all(
                    any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
                    feature = "smp"
                ))]
                native::mail::SEND
                | native::mail::RECV
                | native::mail::WAIT
                | native::mail::WAIT_TASK => {
                    (*frame).gpr[0] = primary::mail_call(frame)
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
    any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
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
    any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
    target_os = "none",
    not(test)
)))]
const fn mmu_b_try_handle_user_data_abort(_frame: *mut El1IrqFrame, _esr: u64, _ec: u64) -> bool {
    false
}
