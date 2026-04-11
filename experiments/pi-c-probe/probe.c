/*
 * Minimal Pi 5 UART probe — independent of the Rust kernel (pi-c meeting).
 *
 * Pinned experiment (scroll): RP1 PL011 @ 0x1c00030000, FUNCSEL=4 on GPIO14/15,
 * 115200 8N1 from 50 MHz clock → IBRD=27, FBRD=8 (Linux bcm2712 line).
 */

#include <stdint.h>

#define RP1_IO_BANK0_BASE UINT64_C(0x1c000d0000)
#define PL011_BASE UINT64_C(0x1c00030000)

#define GPIO14_CTRL (RP1_IO_BANK0_BASE + 0x74u)
#define GPIO15_CTRL (RP1_IO_BANK0_BASE + 0x7cu)

#define UARTDR UINT64_C(0x000)
#define UARTFR UINT64_C(0x018)
#define UARTIBRD UINT64_C(0x024)
#define UARTFBRD UINT64_C(0x028)
#define UARTLCR_H UINT64_C(0x02c)
#define UARTCR UINT64_C(0x030)

static inline uint32_t mmio_read32(uint64_t addr) {
    return *(const volatile uint32_t *)(uintptr_t)addr;
}

static inline void mmio_write32(uint64_t addr, uint32_t v) {
    *(volatile uint32_t *)(uintptr_t)addr = v;
}

static void rp1_mux_uart_gpio14_15(void) {
    uint32_t v;

    v = mmio_read32(GPIO14_CTRL);
    v = (v & ~0x1fu) | 4u;
    mmio_write32(GPIO14_CTRL, v);

    v = mmio_read32(GPIO15_CTRL);
    v = (v & ~0x1fu) | 4u;
    mmio_write32(GPIO15_CTRL, v);

    __asm__ volatile("dsb sy" ::: "memory");
}

static void pl011_wait_tx_not_full(uint64_t base) {
    while ((mmio_read32(base + UARTFR) & (1u << 5)) != 0u) {
        __asm__ volatile("yield");
    }
}

static void pl011_putc(uint64_t base, char c) {
    pl011_wait_tx_not_full(base);
    mmio_write32(base + UARTDR, (uint32_t)(unsigned char)c);
    __asm__ volatile("dsb sy" ::: "memory");
}

static void pl011_init_50mhz_115200(uint64_t base) {
    mmio_write32(base + UARTCR, 0u);
    mmio_write32(base + UARTIBRD, 27u);
    mmio_write32(base + UARTFBRD, 8u);
    mmio_write32(base + UARTLCR_H, 0x70u);
    mmio_write32(base + UARTCR, 0x301u);
    __asm__ volatile("dsb sy" ::: "memory");
}

static void puts_line(uint64_t base, const char *s) {
    while (*s != '\0') {
        pl011_putc(base, *s);
        s++;
    }
}

void probe_main(void) {
    rp1_mux_uart_gpio14_15();
    pl011_init_50mhz_115200(PL011_BASE);

    for (unsigned n = 0; n < 32u; n++) {
        puts_line(PL011_BASE, "it works\r\n");
    }
}
