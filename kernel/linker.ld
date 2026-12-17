/* Stage 0: QEMU virt loads -kernel ELF here. Placed at +1 MiB so the DTB fits in RAM below
 * (QEMU installs /chosen/bootargs into the DTB in [RAM base, image_low); gap was too small at 0x4008_0000).
 */
ENTRY(_start)

SECTIONS
{
    . = 0x40100000;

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

    /* IRQ/FIQ handler C/Rust stack — separate from per-thread stacks so dispatch can use SP safely. */
    . = ALIGN(16);
    . += 0x2000;
    __irq_stack_top = .;

    /* 64 KiB EL1 boot stack (thread 0 idle uses this until first preempt saves a frame here). */
    . = ALIGN(16);
    . += 0x10000;
    __stack_top = .;
}

/* Only the low 2 MiB uses page-granular executable permissions.
 * The first fixed test frame is PA_A in the mmu-b scheduler fixture. */
ASSERT(__rodata_end <= 0x40200000, "QEMU text/rodata exceeds L3 permissions window")
ASSERT(__stack_top <= 0x40a00000, "QEMU kernel overlaps reserved MMU fixture frames")
