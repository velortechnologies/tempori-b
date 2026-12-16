.macro vec_hang
.balign 0x80
1:  b       1b
.endm

.section .vectors, "ax"
.balign 2048
.global vectors
.type vectors, %object
vectors:
    vec_hang
    vec_hang
    vec_hang
    vec_hang
.balign 0x80
    b       el1_sync_vector
.balign 0x80
    b       el1_irq_vector
    /* FIQ from current EL with SP_ELx (offset 0x300) — some models deliver the arch timer as FIQ. */
.balign 0x80
    b       el1_irq_vector
    vec_hang
.balign 0x80
    b el0_sync_vector
.balign 0x80
    b el1_irq_vector
.balign 0x80
    b el1_irq_vector
    vec_hang
    vec_hang
    vec_hang
    vec_hang
    vec_hang

.section .text, "ax"
.global el1_sync_vector
.type el1_sync_vector, %function
el1_sync_vector:
    sub     sp, sp, #272

    stp     x0, x1, [sp, #0]
    stp     x2, x3, [sp, #16]
    stp     x4, x5, [sp, #32]
    stp     x6, x7, [sp, #48]
    stp     x8, x9, [sp, #64]
    stp     x10, x11, [sp, #80]
    stp     x12, x13, [sp, #96]
    stp     x14, x15, [sp, #112]
    stp     x16, x17, [sp, #128]
    stp     x18, x19, [sp, #144]
    stp     x20, x21, [sp, #160]
    stp     x22, x23, [sp, #176]
    stp     x24, x25, [sp, #192]
    stp     x26, x27, [sp, #208]
    stp     x28, x29, [sp, #224]
    str     x30, [sp, #240]

    mrs     x0, ELR_EL1
    mrs     x1, SPSR_EL1
    stp     x0, x1, [sp, #248]
    mrs     x0, sp_el0
    str     x0, [sp, #264]

    mov     x19, sp
    mrs     x9, tpidr_el1
    ldr     x9, [x9, #32]
    mov     sp, x9
    mov     x0, x19
    bl      sync_dispatch_rust
    mov     sp, x19
    mov     x0, x19
    bl      irq_dispatch_asm_tail
    mov     sp, x0

    ldr     x0, [sp, #264]
    msr     sp_el0, x0
    ldp     x0, x1, [sp, #248]
    msr     ELR_EL1, x0
    msr     SPSR_EL1, x1

    ldr     x30, [sp, #240]
    ldp     x28, x29, [sp, #224]
    ldp     x26, x27, [sp, #208]
    ldp     x24, x25, [sp, #192]
    ldp     x22, x23, [sp, #176]
    ldp     x20, x21, [sp, #160]
    ldp     x18, x19, [sp, #144]
    ldp     x16, x17, [sp, #128]
    ldp     x14, x15, [sp, #112]
    ldp     x12, x13, [sp, #96]
    ldp     x10, x11, [sp, #80]
    ldp     x8, x9, [sp, #64]
    ldp     x6, x7, [sp, #48]
    ldp     x4, x5, [sp, #32]
    ldp     x2, x3, [sp, #16]
    ldp     x0, x1, [sp, #0]

    add     sp, sp, #272
    eret

.size el1_sync_vector, . - el1_sync_vector

.global el1_irq_vector
.type el1_irq_vector, %function
el1_irq_vector:
    sub     sp, sp, #272

    stp     x0, x1, [sp, #0]
    stp     x2, x3, [sp, #16]
    stp     x4, x5, [sp, #32]
    stp     x6, x7, [sp, #48]
    stp     x8, x9, [sp, #64]
    stp     x10, x11, [sp, #80]
    stp     x12, x13, [sp, #96]
    stp     x14, x15, [sp, #112]
    stp     x16, x17, [sp, #128]
    stp     x18, x19, [sp, #144]
    stp     x20, x21, [sp, #160]
    stp     x22, x23, [sp, #176]
    stp     x24, x25, [sp, #192]
    stp     x26, x27, [sp, #208]
    stp     x28, x29, [sp, #224]
    str     x30, [sp, #240]

    mrs     x0, ELR_EL1
    mrs     x1, SPSR_EL1
    stp     x0, x1, [sp, #248]
    mrs     x0, sp_el0
    str     x0, [sp, #264]

    mov     x19, sp
    mrs     x9, tpidr_el1
    ldr     x9, [x9, #32]
    mov     sp, x9
    mov     x0, x19
    bl      irq_dispatch_rust
    mov     sp, x19
    mov     x0, x19
    bl      irq_dispatch_asm_tail
    mov     sp, x0

    ldr     x0, [sp, #264]
    msr     sp_el0, x0
    ldp     x0, x1, [sp, #248]
    msr     ELR_EL1, x0
    msr     SPSR_EL1, x1

    ldr     x30, [sp, #240]
    ldp     x28, x29, [sp, #224]
    ldp     x26, x27, [sp, #208]
    ldp     x24, x25, [sp, #192]
    ldp     x22, x23, [sp, #176]
    ldp     x20, x21, [sp, #160]
    ldp     x18, x19, [sp, #144]
    ldp     x16, x17, [sp, #128]
    ldp     x14, x15, [sp, #112]
    ldp     x12, x13, [sp, #96]
    ldp     x10, x11, [sp, #80]
    ldp     x8, x9, [sp, #64]
    ldp     x6, x7, [sp, #48]
    ldp     x4, x5, [sp, #32]
    ldp     x2, x3, [sp, #16]
    ldp     x0, x1, [sp, #0]

    add     sp, sp, #272
    eret

.size el1_irq_vector, . - el1_irq_vector
