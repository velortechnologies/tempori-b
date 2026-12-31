// One self-contained, position-independent EL1 page. No external symbols.
// Entry is nonreturning, already on this PE's private EL1 stack.
// x0 state, x1 done, x2 {{root,entry,sp}}, x3 kernel root, x4 CPU, x5 online.
.section .secondary,"ax"
.balign 4096
.Lvectors:
.rept 8
    b .Lhalt
    .balign 128
.endr
    b .Lsync
    .balign 128
.rept 7
    b .Lhalt
    .balign 128
.endr
.global secondary_entry
.type secondary_entry,%function
secondary_entry:
    msr daifset,#0xf
    msr cntp_ctl_el0,xzr
    msr cntv_ctl_el0,xzr
    adr x6,.Lvectors
    msr vbar_el1,x6
    isb
    stp x0,x1,[sp,#-48]!
    stp x2,x3,[sp,#16]
    str x4,[sp,#32]
    mov x6,#1
    stlr x6,[x5]
.Lcheck:
    ldr x0,[sp]
    ldar x1,[x0]
    cmp x1,#1
    b.eq .Lrun
    wfe
    b .Lcheck
.macro switch_root reg
    dsb ishst
    msr ttbr0_el1,\reg
    isb
    tlbi vmalle1
    dsb ish
    isb
.endm
.Lrun:
    ldr x2,[sp,#16]
    ldp x3,x4,[x2]
    ldr x0,[x2,#16]
    switch_root x3
    msr sp_el0,x0
    msr elr_el1,x4
    mov x2,#0x3c0
    msr spsr_el1,x2
    .irp n,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30
    mov x\n,xzr
    .endr
    eret
.Lsync:
    // Preserve all registers except x0/x1 for returning SVCs.
    stp x2,x3,[sp,#-16]!
    mrs x2,esr_el1
    lsr x3,x2,#26
    cmp x3,#0x15
    b.ne .Lfault
    uxth w2,w2
    cmp w2,#26
    b.ne .Lfault
    mrs x2,spsr_el1
    mov x3,#0xcf
    and x2,x2,x3
    cmp x2,#0xc0
    b.ne .Lbad
    cmp x8,#{exit}
    b.eq .Lexit
    cmp x8,#{cpu_id}
    b.eq .Lcpu
    cmp x8,#{clock_ns}
    b.eq .Lclock
    mov x0,#-38
    mov x1,#38
    b .Lreturn
.Lcpu:
    ldr x0,[sp,#48]
    mov x1,xzr
    b .Lreturn
.Lclock:
    mrs x0,cntpct_el0
    mrs x1,cntfrq_el0
    // Seconds and remainder separately to avoid ticks * 1e9 overflow.
    udiv x2,x0,x1
    msub x0,x2,x1,x0
    movz x3,#0xca00
    movk x3,#0x3b9a,lsl #16
    mul x0,x0,x3
    udiv x0,x0,x1
    madd x0,x2,x3,x0
    mov x1,xzr
.Lreturn:
    ldp x2,x3,[sp],#16
    eret
.Lexit:
    cmp x0,#0
    mov x0,#1
    mov x1,#3
    csel x0,x0,x1,eq
    b .Lfinish
.Lfault:
    mov x0,#2
    b .Lfinish
.Lbad:
    mov x0,#4
.Lfinish:
    add sp,sp,#16
    ldr x3,[sp,#24]
    switch_root x3
    mrs x1,cntp_ctl_el0
    mrs x2,cntv_ctl_el0
    orr x1,x1,x2
    tbz x1,#0,.Lpublish
    mov x0,#4
.Lpublish:
    ldp x1,x2,[sp]
    stlr x0,[x2]
    add x0,x0,#1
    stlr x0,[x1]
    cmp x0,#5
    b.ne .Lcheck
.Lhalt:
    wfe
    b .Lhalt
.balign 4096
