#![no_std]
#![no_main]
use core::{
    arch::{asm, global_asm},
    ptr::{addr_of, addr_of_mut},
};
use tempori::{exit, process::wait_signal};
// Ensure executable code crosses a page boundary. The last instruction
// returns a known value and is executed after every fresh launch.
global_asm!(
    ".section .text.long,\"ax\"",
    " .global long_fn",
    "long_fn:",
    ".rept 1100",
    "nop",
    ".endr",
    "mov x0,#42",
    "ret",
    ".text"
);
unsafe extern "C" {
    fn long_fn() -> u64;
}
#[repr(align(4096))]
struct Block([u8; 8192]);
static mut BSS: Block = Block([0; 8192]);
static mut DATA: u64 = 12345;
static RO: Block = Block([65; 8192]);
#[unsafe(no_mangle)]
unsafe extern "C" fn _start(args: *const u64) -> ! {
    unsafe {
        let arg = args.read_unaligned();
        let case = arg & 255;
        let data = addr_of_mut!(DATA);
        let bss = addr_of_mut!(BSS.0).cast::<u8>();
        let ro = addr_of!(RO.0).cast::<u8>();
        if long_fn() != 42
            || data.read_volatile() != 12345
            || bss.read_volatile() != 0
            || bss.add(8191).read_volatile() != 0
            || ro.add(8191).read_volatile() != 65
        {
            exit(91)
        }
        data.write_volatile(case);
        bss.add(8191).write_volatile(case as u8);
        let top = 0x1_0020_0000u64;
        match case {
            1 | 2 => {
                asm!("str xzr,[{}]",in(reg)top-4*4096);
                if (if case == 2 {
                    tempori::process::signal(arg >> 8, 1).is_err()
                } else {
                    wait_signal(1, u64::MAX) != Ok(1)
                }) || data.read_volatile() != case
                    || bss.add(8191).read_volatile() != case as u8
                {
                    exit(92)
                }
                exit(case)
            }
            3 => asm!("str xzr,[{}]",in(reg)0x1_0000_0000u64),
            4 => asm!("str xzr,[{}]",in(reg)ro),
            5 => asm!("br {}",in(reg)bss,options(noreturn)),
            6 => asm!("str xzr,[{}]",in(reg)top-4*4096-8),
            7 => asm!("br {}",in(reg)ro,options(noreturn)),
            9 => {
                asm!("str xzr,[{}]",in(reg)top-8*4096);
                exit(0)
            }
            10 => asm!("str xzr,[{}]",in(reg)top-8*4096-8),
            8 => {
                tempori::write(core::slice::from_raw_parts(ro.add(4092), 8));
                exit(0)
            }
            _ => {}
        }
        exit(93)
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(94)
}
