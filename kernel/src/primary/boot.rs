//! OS boot policy and ordinary userspace, not part of the secondary PE loop.
use super::*;
pub(super) fn run(dtb: *const u8) -> ! {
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
        #[cfg(all(board = "qemu_virt", feature = "smp"))]
        if let Some(blob) = unsafe { kernel::dtb_as_slice(dtb) } {
            // CPU0, after `ram::init`, before any address-space root is cloned.
            unsafe { kernel::hal::qemu_virt::pci::init_from_dtb(blob) };
        }
        #[cfg(board = "rpi_zero2w")]
        unsafe {
            ram::init_fixed(kernel::bsp::GUEST_RAM_BYTES);
            ram::report();
        }
        #[cfg(any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"))]
        kernel::bsp::uart::puts("temporis stage0: mmu-a: EL1 stage-1 MMU on (identity PA==VA)\n");

        let mut boot_buf = [0u8; 512];
        let bootargs = if let Some(n) = unsafe { copy_chosen_bootargs(dtb, &mut boot_buf) } {
            &boot_buf[..n]
        } else {
            kernel::bsp::uart::puts("bootargs: FDT read failed\n");
            &[]
        };
        #[cfg(any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"))]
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
        #[cfg(any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"))]
        #[cfg(board = "qemu_virt")]
        if plan.probe {
            smp::probe();
        }
        #[cfg(all(
            any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
            not(feature = "smp")
        ))]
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

        // raspi3ap: identity PA==VA without MMU; prove DWC2 core MMIO is reachable.
        #[cfg(all(board = "rpi_zero2w", target_os = "none", not(test)))]
        kernel::bsp::usb::probe_hprt0();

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
        #[cfg(any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"))]
        kernel::bsp::gic::init();

        // raspi3ap has no FDT `-append`: detect fixed-initrd `/sbin/usbinit` and
        // synthesize `smp=2 user=usb` so prepare_jobs + Shared PE can run usbd.
        #[cfg(all(board = "rpi_zero2w", feature = "smp"))]
        let zero_usb_args: &[u8] = b"smp=2 user=usb";
        #[cfg(all(board = "rpi_zero2w", feature = "smp"))]
        let mut zero_usb = false;
        #[cfg(all(board = "rpi_zero2w", feature = "smp"))]
        unsafe {
            kernel::usermode1::probe_usermode1_from_dtb(dtb, |_image, fs| {
                zero_usb = fs.read(b"/sbin/usbinit").is_ok();
            });
        }
        #[cfg(all(board = "rpi_zero2w", feature = "smp"))]
        let plan = if zero_usb {
            kernel::topology::parse(zero_usb_args).expect("smp=2")
        } else {
            plan
        };
        #[cfg(all(board = "rpi_zero2w", feature = "smp"))]
        let bootargs = if zero_usb { zero_usb_args } else { bootargs };

        #[cfg(any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"))]
        if !plan.probe
            && bootargs
                .split(|b| b.is_ascii_whitespace() || *b == 0)
                .any(|s| s.starts_with(b"smp="))
        {
            kernel::bsp::uart::puts("smp: CPU0 shared online\n");
            #[cfg(feature = "smp")]
            {
                crate::prepare_domains(&plan, boot_mode, dtb, bootargs);
            }
        }

        if boot_mode == BootMode::Regular {
            kernel::bsp::uart::puts(NUCLEUS_PARATUS_ASCII);
            unsafe {
                kernel::usermode1::probe_usermode1_from_dtb(dtb, |_image, _fs| {
                    #[cfg(all(board = "rpi_zero2w", feature = "smp"))]
                    if zero_usb {
                        // Dynamic usbinit already prepared; Shared PE takes over.
                        return;
                    }
                    #[cfg(board = "rpi_zero2w")]
                    {
                        // No FDT `-append` on raspi3ap: hello/init path runs `/sbin/init`.
                        el0::run(_image, _fs, b"init");
                    }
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

        #[cfg(not(any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w")))]
        kernel::bsp::gic::init();
        #[cfg(any(board = "rpi4", board = "rpi5"))]
        kernel::bsp::gic::report_bringup_snapshot();
        unsafe { sched::init(boot_mode) };
        #[cfg(all(board = "odroid_n2", feature = "smp"))]
        if boot_mode == BootMode::TestScheduler {
            board_smp::start();
        }
        #[cfg(all(
            any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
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
        #[cfg(all(
            any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
            feature = "smp"
        ))]
        primary::release_jobs();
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
    #[cfg(any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"))]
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

#[cfg(all(
    any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
    feature = "smp"
))]
pub(super) fn prepare_jobs(
    plan: &kernel::topology::Plan,
    boot_mode: BootMode,
    dtb: *const u8,
    bootargs: &[u8],
) {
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
                    | b"user=usb"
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
                primary::prepare_jobs(plan, bootargs, user, fs);
            });
        }
        assert!(primary::has_jobs());
    }
}
