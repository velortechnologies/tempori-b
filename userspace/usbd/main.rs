//! EL0 USB host daemon (`usbd`). Owns the Host Controller backend, enumerates the bus,
//! registers `/bird/dev/sda` with the supervisor while a disk is present and serves its blocks.
//!
//! # Grant path (supervisor, before resume)
//!
//! ```ignore
//! tempori::driver::grant(usbd_pid, Device::Usb0)?;
//! resume(usbd_pid)?;
//! ```
//!
//! `./run-bird smp=2 user=usb` boots [`usbinit`](../usbinit/main.rs), which grants
//! `Device::Usb0` and resumes this process. With `USB_XHCI=1`, qemu-xhci BAR0
//! is live after bind; usbd programs DCBAAP/CRCR/ERST and sets Run/Stop.
//! On Zero / `raspi3ap`, bind selects Dwc2 and usbd programs host channels.
#![no_std]
#![no_main]

mod dwc2;
mod enumerate;
mod host;
mod irq;
mod log;
mod service;
mod xhci;

use dwc2::Dwc2;
use host::StorageHost;
use tempori::driver::{USB_POOL_PAGES, UsbBackend, UsbHost};
use tempori::shm::{Access, create};
use tempori::{exit, line::Line, write};
use xhci::Xhci;

/// Private DMA pool → map → [`UsbHost::bind`] (map required for `dma_owner`).
const DISCOVERY_PAGES: usize = 64;
fn try_bind_host() -> Result<(UsbHost, *mut u8), u64> {
    let pool = create(if cfg!(usb_discovery) {
        DISCOVERY_PAGES
    } else {
        USB_POOL_PAGES
    })?;
    let va = pool.map(Access::ReadWrite)?;
    let host = UsbHost::bind(pool)?;
    Ok((host, va))
}

fn announce_bound(host: &UsbHost) {
    match host.backend() {
        UsbBackend::XhciPci => write(b"usbd: UsbHost bound backend=XhciPci\n"),
        UsbBackend::Dwc2 => write(b"usbd: UsbHost bound backend=Dwc2\n"),
    }
    match host.window_count() {
        Ok(_) => write(b"usbd: catalogue window_count OK\n"),
        Err(_) => write(b"usbd: window_count failed\n"),
    }
    match host.bus_addr(0, 4096) {
        Ok(_) => write(b"usbd: bus_addr(0,4096) OK\n"),
        Err(_) => write(b"usbd: bus_addr failed\n"),
    }
}

fn run() -> Result<(), u64> {
    write(b"usbd: USB host daemon\n");

    match try_bind_host() {
        Ok((host, pool_va)) => {
            announce_bound(&host);
            let regs = host.map(0)?;
            write(
                Line::new(b"usbd: regs mapped len=")
                    .dec(regs.len() as u64)
                    .bytes(),
            );
            match host.backend() {
                UsbBackend::XhciPci => serve(Xhci::bring_up(host, regs, pool_va))?,
                UsbBackend::Dwc2 => serve(Dwc2::bring_up(host, regs, pool_va))?,
            }
        }
        Err(e) => {
            write(b"usbd: UsbHost::bind failed (grant Device::Usb0?)\n");
            return Err(e);
        }
    }

    Ok(())
}

fn serve<H: StorageHost>(host: Result<H, u64>) -> Result<(), u64> {
    match host {
        Ok(mut host) => service::run(&mut host),
        Err(e) => {
            write(b"usbd: controller bring-up failed\n");
            service::no_device();
            Err(e)
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(_args: *const u64) -> ! {
    let e = run().err().unwrap_or(0);
    if e != 0 {
        write(b"usbd: stopped with error\n");
    }
    exit(e)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    write(b"usbd: panic\n");
    exit(220)
}
