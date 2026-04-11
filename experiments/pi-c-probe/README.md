# pi-c — archived minimal C UART probe

Historical evidence artifact (meeting `rtos/meetings/pi-c`). Same load contract as `kernel8.img` (`0x80000`).

- **Build:** `make -C experiments/pi-c-probe probe` or `just pi5-c-probe`
- **Flash + serial:** `just pi5-c-probe-flash` (needs `PI5_HOST`, flesh-ack)
- **CI / laptop:** `just test-pi5-dry` builds this image plus the `rpi5` kernel ELF (no hardware).

The Emperor favors reproducible rites over lost binaries.
