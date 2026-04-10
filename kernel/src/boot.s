.section .text.boot, "ax"
.global _start
.type _start, %function

_start:
    /* QEMU passes DTB pointer in x0; stash before EL2 setup clobbers it. */
    mov     x19, x0
    bl      boot_maybe_disable_dcache_for_mmio
    mov     w1, #'!'
    bl      boot_asm_uart_putc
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

boot_asm_uart_putc:
    ldr     x0, =BOOT_ASM_EARLY_UART_ENABLE
    ldr     x0, [x0]
    cbz     x0, 9f
    ldr     x0, =BOOT_ASM_EARLY_UART_BASE
    ldr     x0, [x0]
8:
    ldr     w2, [x0, #0x18]      /* UARTFR */
    tbnz    w2, #5, 8b           /* TXFF */
    str     w1, [x0]             /* UARTDR */
    dsb     sy
9:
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

    mov     w1, #'+'
    bl      boot_asm_uart_putc
    bl      boot_zero_bss

    mov     x0, x19
    bl      kernel_rust_entry

el1_park:
    wfe
    b       el1_park

.size _start, . - _start
