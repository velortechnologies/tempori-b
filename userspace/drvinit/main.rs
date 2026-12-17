#![no_std]
#![no_main]
use tempori::{driver::*, dynamic::*, exit, inspect, process::*, write};
fn spawn(path: &[u8], arg: u64, cpu: u8) -> Pid {
    Launch {
        cpu,
        priority: 12,
        policy: Policy::Fifo,
        held: true,
        peer: None,
    }
    .spawn(path, arg)
    .unwrap()
}
fn finish(p: Pid, expected: u64) {
    let s = wait(p, now() + 8_000_000_000).unwrap();
    if s != expected {
        exit(if s == 0 { 210 } else { s })
    }
}
const UART: &[u8] = b"/sbin/uartd";
const DMA: &[u8] = b"/sbin/dmad";
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    let sys = inspect::system().unwrap();
    let cpu = (1..sys.cpus)
        .rev()
        .find(|&n| sys.role(n) == Some(inspect::Role::Shared))
        .unwrap() as u8;
    let baseline = inspect::memory().unwrap().free_pages;
    assert!(Uart1::bind().err() == Some(8) && DmaBuffer::alloc(1).err() == Some(8));
    let a = spawn(DMA, 0, 1);
    let b = spawn(UART, 0, cpu);
    grant(a, Device::FwCfg).unwrap();
    assert!(grant(b, Device::FwCfg) == Err(2));
    grant(b, Device::Uart1).unwrap();
    assert!(grant(a, Device::Uart1) == Err(2));
    resume(a).unwrap();
    finish(a, 0);
    assert!(grant(a, Device::FwCfg) == Err(3));
    write(b"driver: DMA signature + limits + exclusive rights OK\n");
    let crash = spawn(DMA, 1, 1);
    grant(crash, Device::FwCfg).unwrap();
    resume(crash).unwrap();
    finish(crash, FAULT);
    for mode in [2, 3] {
        let f = spawn(DMA, mode, 1);
        grant(f, Device::FwCfg).unwrap();
        resume(f).unwrap();
        finish(f, FAULT);
    }
    let again = spawn(DMA, 0, 1);
    grant(again, Device::FwCfg).unwrap();
    resume(again).unwrap();
    finish(again, 0);
    write(b"driver: DMA fault + zeroed restart OK\n");
    let before = inspect::irq(cpu as u64, 40).unwrap().count;
    resume(b).unwrap();
    finish(b, FAULT);
    let pending = inspect::irq(cpu as u64, 40).unwrap().count;
    assert!(pending == before + 1);
    write(b"driver: UART fault pending masked OK\n");
    let k = spawn(UART, 2, cpu);
    grant(k, Device::Uart1).unwrap();
    resume(k).unwrap();
    assert_eq!(recv(k, now() + 2_000_000_000), Ok(2));
    kill(k).unwrap();
    finish(k, KILLED);
    let u = spawn(UART, 1, cpu);
    grant(u, Device::Uart1).unwrap();
    resume(u).unwrap();
    finish(u, 0);
    let after = inspect::irq(cpu as u64, 40).unwrap().count;
    assert_eq!(after - pending, 16);
    assert_eq!(inspect::memory().unwrap().free_pages, baseline);
    write(b"driver: IRQ40 affinity + kill + restart + 8 RX/8 TX + reclaim OK\n");
    exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(211)
}
