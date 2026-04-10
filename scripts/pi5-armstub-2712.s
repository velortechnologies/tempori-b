.section .text
.global _start
.type _start, %function

/*
 * Raspberry Pi 5 bring-up armstub:
 * - run before the kernel handoff
 * - print a visible marker on the inherited firmware UART path
 * - preserve x0 (DTB pointer) for the kernel
 * - jump to the linked kernel entry address at 0x80000
 */
_start:
    mrs     x9, MPIDR_EL1
    and     x9, x9, #0xff
    cbz     x9, 0f
1:
    wfe
    b       1b

0:
    mov     x19, x0
    ldr     x9, =0x1c00030000      /* RP1 UART on the observed board wire (`serial0` / `uart0`). */
    ldr     x10, =armstub_msg
2:
    ldrb    w11, [x10], #1
    cbz     w11, 4f
3:
    ldr     w12, [x9, #0x18]       /* UARTFR */
    tbnz    w12, #5, 3b            /* TXFF */
    str     w11, [x9]              /* UARTDR */
    b       2b

4:
    mov     x0, x19
    ldr     x9, =0x80000
    br      x9

armstub_msg:
    .asciz "temporis armstub: alive\r\n"

.size _start, . - _start
