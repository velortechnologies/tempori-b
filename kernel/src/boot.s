.section .text.boot, "ax"
.global _start
.type _start, %function

_start:
    /* QEMU passes DTB pointer in x0; stash before EL2 setup clobbers it. */
    mov     x19, x0
    mrs     x20, CurrentEL
    ubfx    x20, x20, #2, #2
    cmp     x20, #2
    b.eq    el2_drop
    cmp     x20, #1
    b.eq    el1_boot
park:
    wfe
    b       park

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

    /* Allow ICC_* system registers at EL1 (SRE + disable legacy IRQ/FIQ bypass). */
    mov     x0, #0x7
    msr     ICC_SRE_EL2, x0
    isb

    /* EL1h, DAIF masked — we unmask I after init. */
    mov     x0, #0x3c5
    msr     SPSR_EL2, x0
    adr     x0, el1_boot
    msr     ELR_EL2, x0
    eret

el1_boot:
    ldr     x30, =__stack_top
    mov     sp, x30

    bl      boot_zero_bss

    mov     x0, x19
    bl      kernel_rust_entry

el1_park:
    wfe
    b       el1_park

.size _start, . - _start
