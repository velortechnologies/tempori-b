/* Pi 5 kernel8.img load VMA — same anchor as kernel/linker-rpi5.ld (Omnissiah's offset). */
ENTRY(_start)

SECTIONS
{
    . = 0x80000;

    .text : ALIGN(4096) {
        *(.text.boot)
        *(.text .text.*)
    }

    .rodata : ALIGN(4096) {
        *(.rodata .rodata.*)
    }

    . = ALIGN(16);
    . += 0x10000;
    __stack_top = .;
}
