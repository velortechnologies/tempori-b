/* Explicit PT_GNU_STACK size for the nested SM/CoE/GENET path. */
SECTIONS { .ec_stack (NOLOAD) : { . += 49152; } :stack }
INSERT AFTER .bss;
