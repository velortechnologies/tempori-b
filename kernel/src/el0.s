.section .text,"ax"
.global enter_init
enter_init:
    // Preserve the kernel call frame on SP_EL1, never the EL0 stack.
    stp x19,x20,[sp,#-128]!
    stp x21,x22,[sp,#16]
    stp x23,x24,[sp,#32]
    stp x25,x26,[sp,#48]
    stp x27,x28,[sp,#64]
    stp x29,x30,[sp,#80]
    // Keep the RAMFS context on the private EL1 stack across eret.
    str x2,[sp,#112]
    mrs x2, sp_el0
    mrs x3, daif
    stp x2,x3,[sp,#96]
    msr elr_el1,x0
    msr sp_el0,x1
    // Only scheduled jobs (null context) accept timer/SGI interrupts.
    ldr x2,[sp,#112]
    cmp x2,#0
    mov x2,#0x3c0
    mov x3,#0x300
    csel x2,x3,x2,eq
    msr spsr_el1,x2
    mov x0,x1 // startup block above the initial SP
    .irp n,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30
    mov x\n,xzr
    .endr
    eret

.global el0_sync_vector
el0_sync_vector:
    sub sp,sp,#176
    stp x0,x1,[sp]
    stp x2,x3,[sp,#16]
    stp x4,x5,[sp,#32]
    stp x6,x7,[sp,#48]
    stp x8,x9,[sp,#64]
    stp x10,x11,[sp,#80]
    stp x12,x13,[sp,#96]
    stp x14,x15,[sp,#112]
    stp x16,x17,[sp,#128]
    stp x18,x30,[sp,#144]
    // A synchronous child may overwrite both exception-return registers.
    mrs x0,elr_el1
    mrs x1,spsr_el1
    stp x0,x1,[sp,#160]
    mov x0,sp
    mrs x1,esr_el1
    ldr x2,[sp,#288] // 176-byte trap frame + 112
    bl dispatch_init
    cbnz x0,init_done
    ldp x0,x1,[sp,#160]
    msr elr_el1,x0
    msr spsr_el1,x1
    ldp x0,x1,[sp]
    ldp x2,x3,[sp,#16]
    ldp x4,x5,[sp,#32]
    ldp x6,x7,[sp,#48]
    ldp x8,x9,[sp,#64]
    ldp x10,x11,[sp,#80]
    ldp x12,x13,[sp,#96]
    ldp x14,x15,[sp,#112]
    ldp x16,x17,[sp,#128]
    ldp x18,x30,[sp,#144]
    add sp,sp,#176
    eret
// Both paths have the saved enter_init frame at SP_EL1 after trap unwind.
.global killed_job
killed_job:
    mov x0,#4
    b restore_init
init_done:
    add sp,sp,#176
restore_init:
    ldp x2,x3,[sp,#96]
    msr sp_el0,x2
    ldp x21,x22,[sp,#16]
    ldp x23,x24,[sp,#32]
    ldp x25,x26,[sp,#48]
    ldp x27,x28,[sp,#64]
    ldp x29,x30,[sp,#80]
    ldp x19,x20,[sp],#128
    msr daif,x3
    ret
