/* Raspberry Pi 5 (AArch64): typical `kernel8.img` load address after firmware/ATF handoff.
 * Stage 0: same section layout as `linker.ld`; only the VMA anchor differs from QEMU `virt`.
 */
ENTRY(_start)

SECTIONS
{
    . = 0x80000;

    .text.boot : ALIGN(4096) {
        KEEP(*(.text.boot))
    }

    .text : ALIGN(4096) {
        . = ALIGN(2048);
        KEEP(*(.vectors))
        *(.text .text.*)
    }

    .rodata : ALIGN(4096) {
        *(.rodata .rodata.*)
    }

    .data : ALIGN(4096) {
        *(.data .data.*)
    }

    .bss : ALIGN(4096) {
        __bss_start = .;
        *(.bss .bss.*)
        *(COMMON)
        __bss_end = .;
    }

    . = ALIGN(16);
    . += 0x2000;
    __irq_stack_top = .;

    . = ALIGN(16);
    . += 0x10000;
    __stack_top = .;
}
