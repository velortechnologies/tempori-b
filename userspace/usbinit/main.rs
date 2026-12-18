//! Supervisor for `user=usb`: grant `Device::Usb0` to `/sbin/usbd` and wait.
//!
//! Requires Driver SDK ENABLE=1 (wired in kernel when `user=usb`) and, for
//! qemu-xhci, `USB_XHCI=1` so BAR0 exists at bind time.
#![no_std]
#![no_main]

use tempori::{
    driver::{grant, Device},
    dynamic::*,
    exit, inspect,
    process::*,
    write,
};

const USBD: &[u8] = b"/sbin/usbd";

fn spawn_held(path: &[u8], cpu: u8) -> Pid {
    Launch {
        cpu,
        priority: 12,
        policy: Policy::Fifo,
        held: true,
        peer: None,
    }
    .spawn(path, 0)
    .unwrap()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(_args: *const u64) -> ! {
    write(b"usbinit: supervisor online\n");
    let sys = inspect::system().unwrap();
    let cpu = (1..sys.cpus)
        .rev()
        .find(|&n| sys.role(n) == Some(inspect::Role::Shared))
        .unwrap() as u8;

    let usbd = spawn_held(USBD, cpu);
    grant(usbd, Device::Usb0).unwrap_or_else(|_| {
        write(b"usbinit: grant Usb0 failed\n");
        exit(230)
    });
    assert_eq!(grant(usbd, Device::Usb0), Err(2));
    resume(usbd).unwrap();

    let code = wait(usbd, now() + 15_000_000_000).unwrap_or_else(|_| {
        write(b"usbinit: usbd wait timeout\n");
        exit(231)
    });
    if code != 0 {
        write(b"usbinit: usbd exited non-zero\n");
        exit(if code > 0 && code < 256 { code } else { 232 })
    }
    write(b"usbinit: usbd OK\n");
    exit(0)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    write(b"usbinit: panic\n");
    exit(233)
}
