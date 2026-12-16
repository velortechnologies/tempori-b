.section .text, "ax"
.global switch_context
.type switch_context, %function
/* void switch_context(uint64_t *old_saved_sp, uint64_t new_sp); */
switch_context:
    mov     x2, sp
    str     x2, [x0]
    mov     sp, x1
    ret
.size switch_context, . - switch_context

.global irq_dispatch_asm_tail
.type irq_dispatch_asm_tail, %function
/* uint64_t irq_dispatch_asm_tail(uint64_t frame_sp); */
/* Reads sched_irq_switch: *mut u64 old_saved_sp @0, u64 new_sp @8, u64 new_ttbr0 @16, u64 do_switch @24 (0/1). */
irq_dispatch_asm_tail:
    /* `bl switch_context` clobbers LR; preserve return to el1_*_vector epilogue. */
    mov     x17, x30
    mov     sp, x0
    mrs     x2, tpidr_el1
    ldr     x3, [x2, #24]
    cbz     x3, 1f
    ldr     x0, [x2, #0]
    ldr     x1, [x2, #8]
    ldr     x4, [x2, #16]
    /* `TTBR0` write + ISB + TLBI (local) + DSB/ISB — Cogis barrier recipe (`rtos/meetings/mmu-b`). */
    cbz     x4, 2f
    msr     TTBR0_EL1, x4
    isb
    /* Static tagged roots have private non-global user mappings. */
    lsr     x5, x4, #48
    cbnz    x5, 2f
    dsb     ish
    tlbi    vmalle1
    dsb     ish
    isb
2:
    bl      switch_context
    mov     x30, x17
1:
    mov     x0, sp
    ret
.size irq_dispatch_asm_tail, . - irq_dispatch_asm_tail
