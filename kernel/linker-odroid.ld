/* ARM64 Image: 512 KiB offset from kexec base 0x1a00000. */
ENTRY(_start)

SECTIONS
{
    . = 0x1a80000;

    .text.boot : ALIGN(4096) {
        __text_boot_start = .;
        KEEP(*(.text.boot))
        __text_boot_end = .;
    }

    .text : ALIGN(4096) {
        __text_start = .;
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

__image_bytes = __stack_top - _start;
