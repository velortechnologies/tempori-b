ENTRY(_start)
PHDRS { image PT_LOAD FLAGS(5); }
SECTIONS {
  . = 0x100000000;
  .image : { KEEP(*(.text._start)) *(.text .text.*) *(.rodata .rodata.*) } :image
  .writable : { *(.data .data.*) *(.bss .bss.*) *(COMMON) } :image
  ASSERT(SIZEOF(.writable) == 0, "init must not have writable globals")
  ASSERT(SIZEOF(.image) <= 4096, "init exceeds one page")
  /DISCARD/ : { *(.eh_frame*) *(.comment*) }
}
