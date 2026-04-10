.section .text
.global _start
.type _start, %function

/*
 * Raspberry Pi 5 handoff-control stub:
 * - if this executes, the normal kernel load/jump must stop here
 * - use it to prove whether firmware merely loads or actually executes armstub8-2712.bin
 */
_start:
    mrs     x9, MPIDR_EL1
    and     x9, x9, #0xff
    cbz     x9, 0f
1:
    wfe
    b       1b

0:
    wfe
    b       0b

.size _start, . - _start
