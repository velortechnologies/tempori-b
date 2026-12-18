/* Private stack for netd's bounded socket, packet and IPC storage. */
SECTIONS { .net_stack (NOLOAD) : { . += 262144; } :stack }
INSERT AFTER .bss;
