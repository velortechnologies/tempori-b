//! EL0 USB host daemon (`usbd`). Owns the Host Controller backend and will
//! later enumerate devices and serve Mass Storage / class clients.
//!
//! Driver SDK grant for DWC2 MMIO/IRQ is not available yet (`Device` only
//! lists Uart1 / FwCfg / Virtio0). This binary builds and runs as a stub.
#![no_std]
#![no_main]

mod dwc2;

use dwc2::{Dwc2, MMIO_BASE};
use tempori::usb::bot::{sector0_matches, Cbw, SECTOR0_MARK, SECTOR_SIZE};
use tempori::usb::hc::{HostController, PortId};
use tempori::{exit, write};

fn run() -> Result<(), u64> {
    write(b"usbd: USB host scaffolding (DWC2 stub)\n");
    write(b"usbd: missing Driver SDK grant for DWC2 MMIO/IRQ - see docs/usb-usbd.md\n");

    let mut hc = Dwc2::new();
    if hc.mmio_base != MMIO_BASE {
        return Err(5);
    }

    // Prove BOT packing + marker constant stay aligned with qemu_usb.py.
    let cbw = Cbw::read10(1, 0, 1);
    if cbw.d_cbw_data_transfer_length != SECTOR_SIZE as u32 {
        return Err(3);
    }
    let mut sector = [0u8; SECTOR_SIZE];
    sector[..SECTOR0_MARK.len()].copy_from_slice(SECTOR0_MARK);
    if !sector0_matches(&sector) {
        return Err(3);
    }

    // Stub: port reset fails until the kernel grants the controller.
    match hc.port_reset(PortId(1)) {
        Err(8) => write(b"usbd: DWC2 port_reset stub (no grant) OK\n"),
        Ok(()) => write(b"usbd: unexpected port_reset success\n"),
        Err(_) => return Err(5),
    }

    write(b"usbd: ready (stub)\n");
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
