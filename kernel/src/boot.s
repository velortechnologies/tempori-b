.section .text.boot, "ax"
.global _start
.type _start, %function

_start:
    /* QEMU passes DTB pointer in x0; stash before EL2 setup clobbers it. */
    mov     x19, x0
    /*
     * pi-c / Ferrum: **no RP1 MMIO before EL1** — Pi 5 firmware often hands off at EL2; RP1 PCIe
     * windows may fault at EL2 with no vector installed. System-register work only here (matches
     * the speaking C probe, which touches MMIO only after EL1).
     */
    bl      boot_maybe_disable_dcache_for_mmio
    mrs     x20, CurrentEL
    ubfx    x20, x20, #2, #2
    cmp     x20, #3
    b.eq    el3_drop
    cmp     x20, #2
    b.eq    el2_drop
    cmp     x20, #1
    b.eq    el1_boot
park:
    wfe
    b       park

/*
 * Pi 5: MMU + D-cache off, I-cache invalidate, before first PL011 touch (firmware may leave M|C on).
 * SCTLR_ELx: M=bit0, C=bit2. No stack — uses x0,x1 only; preserves x19 (DTB).
 * Skipped when BOOT_ASM_DCACHE_OFF_FOR_MMIO == 0 (QEMU).
 */
boot_maybe_disable_dcache_for_mmio:
    ldr     x0, =BOOT_ASM_DCACHE_OFF_FOR_MMIO
    ldr     x0, [x0]
    cbz     x0, 9f
    mrs     x1, CurrentEL
    ubfx    x1, x1, #2, #2
    cmp     x1, #3
    b.eq    2f
    cmp     x1, #2
    b.eq    1f
    cmp     x1, #1
    b.ne    9f
    /* EL1 */
    mrs     x0, SCTLR_EL1
    mov     x1, #5
    bic     x0, x0, x1
    msr     SCTLR_EL1, x0
    isb
    ic      iallu
    isb
    b       9f
2:  /* EL3 */
    mrs     x0, SCTLR_EL3
    mov     x1, #5
    bic     x0, x0, x1
    msr     SCTLR_EL3, x0
    isb
    ic      ialluis
    isb
    b       9f
1:  /* EL2 */
    mrs     x0, SCTLR_EL2
    mov     x1, #5
    bic     x0, x0, x1
    msr     SCTLR_EL2, x0
    isb
    ic      ialluis
    isb
9:
    ret

/*
 * Pi firmware may hand off AArch64 kernels at EL3; without this we fall through to `park` forever.
 * SCR_EL3: NS + HCE + RW; SPSR_EL3: DAIF masked, EL2h; eret → `el2_drop` (same path as QEMU).
 */
el3_drop:
    mrs     x0, SCR_EL3
    mov     x1, #(1 << 0 | 1 << 8 | 1 << 10)
    orr     x0, x0, x1
    msr     SCR_EL3, x0
    isb
    mov     x0, #0x3c9
    msr     SPSR_EL3, x0
    adr     x0, el2_drop
    msr     ELR_EL3, x0
    eret

/*
 * RP1 `io_bank0` (RP2040-style): per-pin `GPIO*_CTRL` @ base + 8*n + 4; FUNCSEL = bits [4:0].
 * CPU phys `0x1c000d0000` = same 0x1c… window as RP1 PL011 (`0x400d0000` bus view).
 * FUNCSEL 4 = UART on GPIO14/15 per lab bring-up notes — verify vs DTS if silent persists.
 * Preserves x19; uses x0,x10,x11,x12; no stack.
 */
boot_rp1_mux_uart_gpio14_15:
    ldr     x0, =BOOT_ASM_RP1_GPIO_MUX_ENABLE
    ldr     x0, [x0]
    cbz     x0, .Lmux_done
    movz    x10, #0
    movk    x10, #0xd000, lsl #16
    movk    x10, #0x1c00, lsl #32
    add     x11, x10, #0x74         /* GPIO14_CTRL */
    ldr     w12, [x11]
    bic     w12, w12, #0x1f
    orr     w12, w12, #4
    str     w12, [x11]
    dsb     sy
    add     x11, x10, #0x7c         /* GPIO15_CTRL */
    ldr     w12, [x11]
    bic     w12, w12, #0x1f
    orr     w12, w12, #4
    str     w12, [x11]
    dsb     sy
.Lmux_done:
    ret

/*
 * PL011 TX one char: `x0` = MMIO base, `w1` = ASCII (no global enable — caller gates fan-out).
 * Clobbers x0, x1, x2. Skips if base == 0.
 */
boot_asm_putc_at:
    cbz     x0, .Lputc_at_done
.Lputc_at_wait:
    ldr     w2, [x0, #0x18]      /* UARTFR */
    tbnz    w2, #5, .Lputc_at_wait /* TXFF */
    str     w1, [x0]             /* UARTDR */
    dsb     sy
.Lputc_at_done:
    ret

/*
 * Pi 5 diagnostic only (`BOOT_ASM_EARLY_FANOUT_ENABLE`): 'R' @ RP1, '4' @ legacy SoC UART
 * (wrong chip — proves the wire if firmware identity is confused).
 */
boot_asm_diag_uart_fanout:
    ldr     x0, =BOOT_ASM_EARLY_FANOUT_ENABLE
    ldr     x0, [x0]
    cbz     x0, .Lfan_done
    ldr     x0, =BOOT_ASM_FANOUT0_BASE
    ldr     x0, [x0]
    mov     w1, #'R'
    bl      boot_asm_putc_at
    ldr     x0, =BOOT_ASM_FANOUT1_BASE
    ldr     x0, [x0]
    mov     w1, #'4'
    bl      boot_asm_putc_at
.Lfan_done:
    ret

boot_asm_uart_putc:
    ldr     x0, =BOOT_ASM_EARLY_UART_ENABLE
    ldr     x0, [x0]
    cbz     x0, .Lupc_done
    ldr     x0, =BOOT_ASM_EARLY_UART_BASE
    ldr     x0, [x0]
    b       boot_asm_putc_at
.Lupc_done:
    ret

el2_drop:
    /*
     * HCR_EL2: RW (AArch64 EL1), API/APK (let EL1 use some system regs cleanly).
     * CNTVOFF_EL2: zero so CNTPCT/CNTP_* at EL1 match the physical counter.
     */
    mrs     x0, HCR_EL2
    mov     x1, #(1 << 31)
    orr     x0, x0, x1
    orr     x0, x0, #(1 << 11)
    orr     x0, x0, #(1 << 10)
    /* TGE must be 0 so EL1 IRQ/FIQ routing behaves as a normal guest. */
    bic     x0, x0, #(1 << 27)
    msr     HCR_EL2, x0
    msr     CNTVOFF_EL2, xzr

    /* Unmask EL1 access to phys + virt generic timer/counter (QEMU may need more than PCEN/PCTEN). */
    mrs     x0, CNTHCTL_EL2
    mov     x1, #0xff
    orr     x0, x0, x1
    msr     CNTHCTL_EL2, x0

    /* Do not trap SIMD/FP at EL1 (stage 0 does not save FP/SIMD). */
    mov     x0, #0
    msr     CPTR_EL2, x0

    /*
     * Allow ICC_* system registers at EL1 on GICv3-only builds.
     * Pi 5 uses GIC-400, so touching ICC_SRE_EL2 here can die before Rust speaks.
     */
    ldr     x0, =BOOT_ASM_EL2_GICV3_SRE_ENABLE
    ldr     x0, [x0]
    cbz     x0, 0f
    mov     x0, #0x7
    msr     ICC_SRE_EL2, x0
    isb
0:

    /* EL1 enters with M|C off if Pi 5 gate is on (see boot_maybe_disable_dcache_for_mmio). */
    ldr     x2, =BOOT_ASM_DCACHE_OFF_FOR_MMIO
    ldr     x2, [x2]
    cbz     x2, 1f
    mrs     x3, SCTLR_EL1
    mov     x4, #5
    bic     x3, x3, x4
    msr     SCTLR_EL1, x3
    isb
1:

    /* EL1h, DAIF masked — we unmask I after init. */
    mov     x0, #0x3c5
    msr     SPSR_EL2, x0
    adr     x0, el1_boot
    msr     ELR_EL2, x0
    eret

el1_boot:
    ldr     x30, =__stack_top
    mov     sp, x30
    /* RP1 mux + early PL011 markers (moved from `_start` — must run at EL1 on Pi 5). */
    bl      boot_maybe_disable_dcache_for_mmio
    bl      boot_rp1_mux_uart_gpio14_15
    mov     w1, #'0'
    bl      boot_asm_uart_putc
    mov     w1, #'1'
    bl      boot_asm_uart_putc
    bl      boot_asm_diag_uart_fanout
    mov     w1, #'2'
    bl      boot_asm_uart_putc
    bl      boot_ferrum_bang

    /* Stage 3: EL1 stack valid. */
    mov     w1, #'3'
    bl      boot_asm_uart_putc
    bl      boot_zero_bss
    /* Stage 4: before Rust — last asm breadcrumb. */
    mov     w1, #'4'
    bl      boot_asm_uart_putc

    mov     x0, x19
    bl      kernel_rust_entry

el1_park:
    wfe
    b       el1_park

.size _start, . - _start
