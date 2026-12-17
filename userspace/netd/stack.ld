/* Private stack for netd's bounded socket, packet and IPC storage. */
SECTIONS { .net_stack (NOLOAD) : { . += 65536; } :stack }
INSERT AFTER .bss;
