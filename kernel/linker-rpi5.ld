/* Raspberry Pi 5 (AArch64): typical `kernel8.img` load address after firmware/ATF handoff.
 * Stage 0: same section layout as `linker.ld`; only the VMA anchor differs from QEMU `virt`.
 */
ENTRY(_start)

SECTIONS
{
    . = 0x80000;

    .text.boot : ALIGN(4096) {
        __text_boot_start = .;
        KEEP(*(.text.boot))
        __text_boot_end = .;
    }

    .secondary : ALIGN(4096) {
        __text_start = .;
        KEEP(*(.secondary))
    }
    ASSERT(SIZEOF(.secondary) == 0 || SIZEOF(.secondary) == 4096, "secondary page overflow")
    .text : ALIGN(4096) {
        . = ALIGN(2048);
        KEEP(*(.vectors))
        *(.text .text.*)
        . = ALIGN(4096);
        __text_end = .;
    }

    .rodata : ALIGN(4096) {
        __rodata_start = .;
        *(.rodata .rodata.*)
        . = ALIGN(4096);
        __rodata_end = .;
    }

    .data : ALIGN(4096) {
        __data_start = .;
        *(.data .data.*)
        . = ALIGN(4096);
        __data_end = .;
    }

    .bss : ALIGN(4096) {
        __bss_start = .;
        KEEP(*(.bss.mmu_early))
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
