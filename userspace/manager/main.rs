//! EL0 policy. The privileged launcher receives only actions, not paths from clients.
#![no_std]
#![no_main]
use tempori::{
    dynamic::{recv, send},
    exit,
};
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    // Service 0 is the coupled network group, 1 an optional RAMFS service.
    let mut enabled = [true, cfg!(enable_beacon)];
    let mut attempts = [0; 2];
    loop {
        let cmd = recv(0, u64::MAX).unwrap();
        let k = (cmd & 1) as usize;
        let action = match cmd >> 1 {
            1 => {
                enabled[k] = true;
                0
            } // enable supervision; no immediate start
            2 => 1, // idempotent start
            3 => {
                attempts[k] = 0;
                2
            } // restart
            4 => {
                if enabled[k] && attempts[k] < 3 {
                    attempts[k] += 1;
                    2
                } else {
                    3
                }
            }
            5 => u64::from(enabled[k]), // bootstrap
            _ => 4,
        };
        send(0, action).unwrap();
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(162)
}
