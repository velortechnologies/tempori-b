.section .text.boot, "ax"
.global _start
.type _start, %function

/*
 * Entry: Pi firmware may hand AArch64 kernels at EL3, EL2, or EL1.
 * No DTB, no Rust — stack, optional EL drop, then probe_main.
 * Pi 5: never touch ICC_SRE_EL2 (GIC-400 — would fault like the kernel stub).
 */
_start:
    mrs     x20, CurrentEL
    ubfx    x20, x20, #2, #2
    cmp     x20, #3
    b.eq    el3_drop
    cmp     x20, #2
    b.eq    el2_drop
    cmp     x20, #1
    b.eq    el1_probe
    b       park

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

el2_drop:
    mrs     x0, HCR_EL2
    mov     x1, #(1 << 31)
    orr     x0, x0, x1
    orr     x0, x0, #(1 << 11)
    orr     x0, x0, #(1 << 10)
    bic     x0, x0, #(1 << 27)
    msr     HCR_EL2, x0
    msr     CNTVOFF_EL2, xzr

    mrs     x0, CNTHCTL_EL2
    mov     x1, #0xff
    orr     x0, x0, x1
    msr     CNTHCTL_EL2, x0

    mov     x0, #0
    msr     CPTR_EL2, x0

    /* EL1 enters with M|C off before first device MMIO (same rite as kernel boot.s for rpi5). */
    mrs     x3, SCTLR_EL1
    mov     x4, #5
    bic     x3, x3, x4
    msr     SCTLR_EL1, x3
    isb
    ic      iallu
    isb

    mov     x0, #0x3c5
    msr     SPSR_EL2, x0
    adr     x0, el1_probe
    msr     ELR_EL2, x0
    eret

el1_probe:
    /* Firmware-only EL1 path: D-cache may still be on — align with kernel gate. */
    mrs     x0, CurrentEL
    ubfx    x0, x0, #2, #2
    cmp     x0, #1
    b.ne    1f
    mrs     x3, SCTLR_EL1
    mov     x4, #5
    bic     x3, x3, x4
    msr     SCTLR_EL1, x3
    isb
    ic      iallu
    isb
1:
    ldr     x30, =__stack_top
    mov     sp, x30
    bl      probe_main

park:
    wfe
    b       park

.size _start, . - _start
