//! Raw boot + vector table (aarch64). Kept out of `lib.rs` so `cargo test` on the host never assembles it.

core::arch::global_asm!(include_str!("boot.s"));

// pi-c (Ferrum): hardcoded `!` on RP1 PL011 before any `BOOT_ASM_*`-gated UART — see `rtos/meetings/pi-c`.
#[cfg(rtos_board = "rpi5")]
core::arch::global_asm!(
    r#"
.section .text.boot, "ax"
.global boot_ferrum_bang
.type boot_ferrum_bang, %function
boot_ferrum_bang:
    mov     x21, x30
    /* Hardcoded RP1 PL011 base — no Rust static; TXFF wait via `boot_asm_putc_at` (EL1 only). */
    movz    x0, #0
    movk    x0, #0x0003, lsl #16
    movk    x0, #0x001c, lsl #32
    mov     w1, #'!'
    bl      boot_asm_putc_at
    mov     x30, x21
    ret
.size boot_ferrum_bang, . - boot_ferrum_bang
"#
);

#[cfg(rtos_board = "qemu_virt")]
core::arch::global_asm!(
    r#"
.section .text.boot, "ax"
.global boot_ferrum_bang
.type boot_ferrum_bang, %function
boot_ferrum_bang:
    ret
.size boot_ferrum_bang, . - boot_ferrum_bang
"#
);

core::arch::global_asm!(include_str!("vectors.s"));
core::arch::global_asm!(include_str!("switch.s"));
