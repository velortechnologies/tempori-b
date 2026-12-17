.text
.arch armv8-a+simd
.global dyn_fp_save
dyn_fp_save:
    stp q0,q1,[x0,#0]
    stp q2,q3,[x0,#32]
    stp q4,q5,[x0,#64]
    stp q6,q7,[x0,#96]
    stp q8,q9,[x0,#128]
    stp q10,q11,[x0,#160]
    stp q12,q13,[x0,#192]
    stp q14,q15,[x0,#224]
    stp q16,q17,[x0,#256]
    stp q18,q19,[x0,#288]
    stp q20,q21,[x0,#320]
    stp q22,q23,[x0,#352]
    stp q24,q25,[x0,#384]
    stp q26,q27,[x0,#416]
    stp q28,q29,[x0,#448]
    stp q30,q31,[x0,#480]
    mrs x1,fpcr
    str x1,[x0,#512]
    mrs x1,fpsr
    str x1,[x0,#520]
    mrs x1,tpidr_el0
    str x1,[x0,#528]
    mrs x1,tpidrro_el0
    str x1,[x0,#536]
    ret
.global dyn_fp_load
dyn_fp_load:
    ldp q0,q1,[x0,#0]
    ldp q2,q3,[x0,#32]
    ldp q4,q5,[x0,#64]
    ldp q6,q7,[x0,#96]
    ldp q8,q9,[x0,#128]
    ldp q10,q11,[x0,#160]
    ldp q12,q13,[x0,#192]
    ldp q14,q15,[x0,#224]
    ldp q16,q17,[x0,#256]
    ldp q18,q19,[x0,#288]
    ldp q20,q21,[x0,#320]
    ldp q22,q23,[x0,#352]
    ldp q24,q25,[x0,#384]
    ldp q26,q27,[x0,#416]
    ldp q28,q29,[x0,#448]
    ldp q30,q31,[x0,#480]
    ldr x1,[x0,#512]
    msr fpcr,x1
    ldr x1,[x0,#520]
    msr fpsr,x1
    ldr x1,[x0,#528]
    msr tpidr_el0,x1
    ldr x1,[x0,#536]
    msr tpidrro_el0,x1
    ret
