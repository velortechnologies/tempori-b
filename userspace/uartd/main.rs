#![no_std]
#![no_main]
use tempori::{driver::*, dynamic::send, exit, process::now};
const DR: usize = 0;
const MASK: usize = 0x38;
const MIS: usize = 0x40;
const CLEAR: usize = 0x44;
const RX: u32 = 16;
const TX: u32 = 32;
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(arg: *const u64) -> ! {
    let mode = unsafe { arg.read_unaligned() };
    let (u, irq) = Uart1::bind().unwrap();
    assert!(
        tempori::inspect::mappings(tempori::process::pid().unwrap()).any(|r| r.is_ok_and(|v| v
            .kind
            == tempori::inspect::Kind::Mmio
            && v.flags == 6
            && v.bytes == 4096))
    );
    assert!(Uart1::bind().err() == Some(2) && DmaBuffer::alloc(1).err() == Some(8));
    unsafe {
        u.write(0x24, 13);
        u.write(0x28, 1);
        u.write(0x2c, 3 << 5);
        u.write(0x30, 0x301);
        u.write(CLEAR, 0x7ff);
        irq.mask().unwrap();
        assert_eq!(irq.wait(now() + 1_000_000), Err(6));
        if mode == 2 {
            irq.unmask().unwrap();
            send(0, 2).unwrap();
            let _ = irq.wait(u64::MAX);
            exit(215)
        }
        for k in 0..8u32 {
            u.write(MASK, RX);
            u.write(DR, if mode == 0 { 88 } else { 82 });
            u.write(CLEAR, TX);
            irq.unmask().unwrap();
            let ev = irq
                .wait(now() + 3_000_000_000)
                .unwrap_or_else(|_| exit(216));
            if u.read(MIS) & RX == 0 {
                exit(217)
            }
            assert_eq!(irq.wait(0), Ok(ev));
            assert_eq!(irq.ack(ev + 1), Err(3));
            assert_eq!(irq.unmask(), Err(2));
            if mode == 0 {
                tempori::dynamic::sleep_until(now() + 3_000_000);
                core::arch::asm!("brk #4", options(noreturn))
            }
            let data = u.read(DR) & 255;
            assert_eq!(data, 65 + k);
            u.write(MASK, 0);
            u.write(CLEAR, RX);
            irq.ack(ev).unwrap();
            assert_eq!(irq.ack(ev), Err(3));
            u.write(MASK, TX);
            u.write(DR, data);
            let tx = irq
                .wait(now() + 1_000_000_000)
                .unwrap_or_else(|_| exit(218));
            assert!(tx > ev && u.read(MIS) & TX != 0);
            u.write(MASK, 0);
            u.write(CLEAR, TX);
            irq.ack(tx).unwrap();
            irq.mask().unwrap();
        }
    }
    exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(219)
}
