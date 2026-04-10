/* Stage 0: QEMU virt loads -kernel ELF here. Placed at +1 MiB so the DTB fits in RAM below
 * (QEMU installs /chosen/bootargs into the DTB in [RAM base, image_low); gap was too small at 0x4008_0000).
 */
ENTRY(_start)

SECTIONS
{
    . = 0x40100000;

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

    /* IRQ/FIQ handler C/Rust stack — separate from per-thread stacks so dispatch can use SP safely. */
    . = ALIGN(16);
    . += 0x2000;
    __irq_stack_top = .;

    /* 64 KiB EL1 boot stack (thread 0 idle uses this until first preempt saves a frame here). */
    . = ALIGN(16);
    . += 0x10000;
    __stack_top = .;
}
