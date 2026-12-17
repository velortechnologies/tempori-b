//! EL0 USB host daemon (`usbd`). Owns the Host Controller backend and will
//! later enumerate devices and serve Mass Storage / class clients.
//!
//! # Grant path (supervisor, before resume)
//!
//! ```ignore
//! tempori::driver::grant(usbd_pid, Device::Usb0)?;
//! resume(usbd_pid)?;
//! ```
//!
//! `./run smp=2 user=usb` boots [`usbinit`](../usbinit/main.rs), which grants
//! `Device::Usb0` and resumes this process. With `USB_XHCI=1`, qemu-xhci BAR0
//! is live after bind; usbd programs DCBAAP/CRCR/ERST and sets Run/Stop.
//! On Zero / `raspi3ap`, bind selects Dwc2 and usbd programs host channels.
#![no_std]
#![no_main]

mod dwc2;
mod enumerate;
mod log;
mod transport;
mod xhci;

use dwc2::{Dwc2, MMIO_BASE};
use tempori::driver::{USB_POOL_PAGES, UsbBackend, UsbHost};
use tempori::shm::{Access, create};
use tempori::{exit, write};
use tempori_usb::bot::{Cbw, SECTOR_SIZE, SECTOR0_MARK, sector0_matches};
use tempori_usb::hc::{HostController, PortId};
use tempori_usb::vfs_names::{DEV_SDA, SYS_USB_CONTROLLER0};
use xhci::Xhci;

/// Bird-visible stub: print reserved `/bird/…` paths (vfsd lists the sys tree
/// when mounted; usbd under `user=usb` has no REGISTER channel yet).
pub(crate) fn publish_vfs_stub() {
    write(b"usbd: vfs ");
    write(SYS_USB_CONTROLLER0.as_bytes());
    write(b"\n");
    write(b"usbd: vfs ");
    write(DEV_SDA.as_bytes());
    write(b"\n");
    write(b"usbd: vfs published\n");
}

/// Private DMA pool → map → [`UsbHost::bind`] (map required for `dma_owner`).
fn try_bind_host() -> Result<(UsbHost, *mut u8), u64> {
    let pool = create(USB_POOL_PAGES)?;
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

/// Local HC trait stub used when the lease is missing.
fn run_dwc2_hc_stub() -> Result<(), u64> {
    let mut hc = Dwc2::new_stub();
    if hc.mmio_base != MMIO_BASE {
        return Err(5);
    }

    match hc.port_reset(PortId(1)) {
        Err(8) => write(b"usbd: DWC2 port_reset stub (no channels) OK\n"),
        Ok(()) => write(b"usbd: unexpected port_reset success\n"),
        Err(_) => return Err(5),
    }
    Ok(())
}

fn bot_self_check() -> Result<(), u64> {
    let cbw = Cbw::read10(1, 0, 1);
    if cbw.d_cbw_data_transfer_length != SECTOR_SIZE as u32 {
        return Err(3);
    }
    let mut sector = [0u8; SECTOR_SIZE];
    sector[..SECTOR0_MARK.len()].copy_from_slice(SECTOR0_MARK);
    if !sector0_matches(&sector) {
        return Err(3);
    }
    Ok(())
}

fn run_dwc2(host: UsbHost, pool_va: *mut u8) -> Result<(), u64> {
    match host.window(0) {
        Ok(w) if w.mmio_live && w.fixed_pa => {
            write(b"usbd: Dwc2 window mmio_live=1\n");
            match host.read(0, 0x40) {
                Ok(id) => {
                    write(b"usbd: Dwc2 GSNPSID mediated OK\n");
                    let _ = id;
                }
                Err(_) => write(b"usbd: Dwc2 GSNPSID mediated failed\n"),
            }
        }
        _ => {
            write(b"usbd: Dwc2 - awaiting live MMIO + host channels\n");
            let _ = host.reset();
            run_dwc2_hc_stub()?;
            publish_vfs_stub();
            return Ok(());
        }
    }

    // Keep the lease: bring_up consumes host for channel programming.
    match Dwc2::bring_up(host, pool_va) {
        Ok(_) => Ok(()),
        Err(e) => {
            write(b"usbd: dwc2 bring_up failed\n");
            // Honest partial progress only — never fake sector0 OK.
            Err(e)
        }
    }
}

fn run() -> Result<(), u64> {
    write(b"usbd: USB host daemon\n");
    bot_self_check()?;

    match try_bind_host() {
        Ok((host, pool_va)) => {
            announce_bound(&host);
            match host.backend() {
                UsbBackend::XhciPci => {
                    // VFS stub is printed from Xhci after BOT sector0 OK only.
                    let _xhci = Xhci::bring_up(host, pool_va)?;
                }
                UsbBackend::Dwc2 => {
                    run_dwc2(host, pool_va)?;
                }
            }
        }
        Err(_) => {
            write(b"usbd: UsbHost::bind failed (grant Device::Usb0?) - HC stub\n");
            run_dwc2_hc_stub()?;
            publish_vfs_stub();
        }
    }

    write(b"usbd: ready\n");
    Ok(())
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
