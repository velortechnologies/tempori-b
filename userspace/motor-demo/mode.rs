#![no_std]
#![no_main]
// Privileged subcommand only; the ordinary demo never receives device access.
use tempori::{ethercat::Ethercat, exit, write};
mod models;
mod timing;
fn run() -> Result<bool, u64> {
    let mut bus = unsafe { Ethercat::open("/dev/ethercat0")? };
    let mut name = [0; 128];
    let n = bus.sdo_upload(0, models::INDEX, 0, &mut name)?;
    if !models::supported(&name[..n]) {
        return Err(33);
    }
    tempori_tgz::set_axis1_csp_period(&mut bus, timing::PERIOD_US)
}
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    match run() {
        Ok(changed) => {
            write(if changed {
                b"motor-demo: axis 1 CSP and 2 ms verified\n"
            } else {
                b"motor-demo: axis 1 already CSP at 2 ms\n"
            });
            exit(0)
        }
        Err(e) => {
            write(match e {
                33 => b"motor-demo: unsupported model\n",
                18 => b"motor-demo: inhibited axes and PRE-OP required\n",
                11 => b"motor-demo: mode/timing readback failed; inspect before retry\n",
                3 => b"motor-demo: check station, D-Mode and CSP mapping\n",
                _ => b"motor-demo: bus error; check drive state\n",
            });
            exit(1)
        }
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(214)
}
