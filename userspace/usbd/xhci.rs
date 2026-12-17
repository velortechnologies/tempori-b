//! qemu-xhci / VL805 operational bring-up via [`UsbHost`] mediated MMIO.
//!
//! Stops after Halt → Reset → pagesize → DCBAAP/CRCR/ERST → Run/Stop and a
//! PORTSC read. Enumeration, doorbells, and BOT READ(10) are TODO — do not
//! claim Mass Storage success from this module.

use tempori::driver::UsbHost;
use tempori::dynamic::sleep_until;
use tempori::process::now;
use tempori::usb::hc::{
    Completion, DeviceAddress, Endpoint, HostController, PortId, SetupPacket,
};
use tempori::usb::xhci::{
    cap, crcr, max_ports, max_scratchpads, max_slots, op, pool, portsc_offset, rt, usbcmd, usbsts,
    ErstEntry, Trb, RING_TRBS,
};
use tempori::write;

/// xHCI HostController wrapper. Bring-up only; transfers return denied.
#[allow(dead_code)]
pub struct Xhci {
    host: UsbHost,
    op_base: u64,
    rt_base: u64,
    max_ports: u8,
}

impl Xhci {
    /// Halt/reset HC, program rings from the mapped DMA pool, set Run/Stop.
    ///
    /// `pool_va` must be the mapped `USB_POOL_PAGES` object already pinned by
    /// [`UsbHost::bind`]. Pool layout: [`tempori::usb::xhci::pool`].
    pub fn bring_up(host: UsbHost, pool_va: *mut u8) -> Result<Self, u64> {
        let cap0 = host.read(0, cap::CAPLENGTH)?;
        let hcs1 = host.read(0, cap::HCSPARAMS1)?;
        let hcs2 = host.read(0, cap::HCSPARAMS2)?;
        let rts_off = host.read(0, cap::RTSOFF)? as u64 & !0x1f;
        let cap_len = (cap0 & 0xff) as u64;
        let op_base = cap_len;
        let rt_base = rts_off;
        let slots = max_slots(hcs1);
        let ports = max_ports(hcs1) as u8;
        let scratch = max_scratchpads(hcs2);

        write(b"usbd: xhci caps caplen=0x");
        write_hex8(cap_len as u32);
        write(b" slots=");
        write_dec(slots);
        write(b" ports=");
        write_dec(ports as u32);
        write(b"\n");

        halt_and_reset(&host, op_base)?;

        let pagesize = host.read(0, op_base + op::PAGESIZE)?;
        if pagesize & 1 == 0 {
            write(b"usbd: xhci pagesize unsupported\n");
            return Err(5);
        }

        // Zero the bring-up pages; SHM create already zeroed, but re-clear rings.
        unsafe {
            core::ptr::write_bytes(pool_va.add(pool::DCBAA_OFF), 0, 0x1000);
            core::ptr::write_bytes(pool_va.add(pool::CMD_RING_OFF), 0, 0x1000);
            core::ptr::write_bytes(pool_va.add(pool::EVT_RING_OFF), 0, 0x1000);
            core::ptr::write_bytes(pool_va.add(pool::ERST_OFF), 0, 0x1000);
        }

        if scratch > 0 {
            // TODO(xhci): allocate one page per scratchpad beyond the array.
            // qemu-xhci often reports 0; refuse rather than half-init.
            if scratch > 8 {
                write(b"usbd: xhci scratchpads too many\n");
                return Err(5);
            }
            let arr = host.bus_addr(pool::SCRATCH_ARRAY_OFF, 4096)?;
            for i in 0..scratch as usize {
                let buf_off = pool::SCRATCH_BUF0_OFF + i * 4096;
                if buf_off + 4096 > 16 * 4096 {
                    return Err(5);
                }
                let ba = host.bus_addr(buf_off, 4096)?;
                unsafe {
                    let p = pool_va.add(pool::SCRATCH_ARRAY_OFF + i * 8) as *mut u64;
                    p.write_volatile(ba);
                }
            }
            unsafe {
                let dcbaa0 = pool_va.add(pool::DCBAA_OFF) as *mut u64;
                dcbaa0.write_volatile(arr);
            }
        }

        let dcbaap = host.bus_addr(pool::DCBAA_OFF, 4096)?;
        write64(&host, op_base + op::DCBAAP, dcbaap)?;

        // Command ring: Link TRB at last slot → head, Toggle Cycle.
        let cmd_bus = host.bus_addr(pool::CMD_RING_OFF, 4096)?;
        let link = Trb::link(cmd_bus, true, true);
        unsafe {
            let slot = pool_va.add(pool::CMD_RING_OFF + (RING_TRBS - 1) * 16) as *mut Trb;
            slot.write_volatile(link);
        }
        write64(&host, op_base + op::CRCR, cmd_bus | crcr::RCS)?;

        let evt_bus = host.bus_addr(pool::EVT_RING_OFF, 4096)?;
        let erst_bus = host.bus_addr(pool::ERST_OFF, 4096)?;
        let erst = ErstEntry::new(evt_bus, RING_TRBS as u32);
        unsafe {
            let p = pool_va.add(pool::ERST_OFF) as *mut ErstEntry;
            p.write_volatile(erst);
        }
        host.write(0, rt_base + rt::ERSTSZ, 1)?;
        write64(&host, rt_base + rt::ERSTBA, erst_bus)?;
        write64(&host, rt_base + rt::ERDP, evt_bus)?;

        let max_slots_en = if slots == 0 { 1 } else { slots };
        host.write(0, op_base + op::CONFIG, max_slots_en)?;

        // Run the HC (no INTE — MSI/ITS not wired).
        let cmd = host.read(0, op_base + op::USBCMD)?;
        host.write(0, op_base + op::USBCMD, (cmd & !usbcmd::INTE) | usbcmd::RS)?;

        // Poll until not halted (or timeout).
        let mut ran = false;
        for _ in 0..100 {
            let sts = host.read(0, op_base + op::USBSTS)?;
            if sts & usbsts::HCH == 0 {
                ran = true;
                break;
            }
            sleep_until(now() + 1_000_000);
        }
        if !ran {
            write(b"usbd: xhci run failed (still halted)\n");
            return Err(6);
        }
        write(b"usbd: xhci run\n");

        if ports >= 1 {
            let psc = host.read(0, portsc_offset(op_base, 1))?;
            write(b"usbd: xhci PORTSC1=0x");
            write_hex8(psc);
            write(b"\n");
        }

        // TODO(xhci): enable slot, address device, configure MSC eps, BOT READ(10).
        write(b"usbd: xhci BOT READ(10) TODO (no enum/doorbell yet)\n");

        Ok(Self {
            host,
            op_base,
            rt_base,
            max_ports: ports,
        })
    }

}

impl HostController for Xhci {
    fn port_reset(&mut self, port: PortId) -> Result<(), u64> {
        // TODO(xhci): write PORTSC PR, wait for PED; needs event ring / poll.
        let _ = (self.op_base, self.rt_base, port, self.max_ports);
        Err(8)
    }

    fn control(
        &mut self,
        _addr: DeviceAddress,
        _setup: &SetupPacket,
        _data: &mut [u8],
    ) -> Result<Completion, u64> {
        // TODO(xhci): Setup/Data/Status TRBs on EP0 transfer ring + doorbell.
        Err(8)
    }

    fn bulk_in(&mut self, _ep: Endpoint, _buf: &mut [u8]) -> Result<Completion, u64> {
        // TODO(xhci): Normal TRBs for MSC bulk IN after Configure Endpoint.
        Err(8)
    }

    fn bulk_out(&mut self, _ep: Endpoint, _buf: &[u8]) -> Result<Completion, u64> {
        // TODO(xhci): Normal TRBs for MSC bulk OUT (CBW / data).
        Err(8)
    }
}

fn halt_and_reset(host: &UsbHost, op_base: u64) -> Result<(), u64> {
    let sts = host.read(0, op_base + op::USBSTS)?;
    if sts & usbsts::HCH == 0 {
        let cmd = host.read(0, op_base + op::USBCMD)?;
        host.write(0, op_base + op::USBCMD, cmd & !usbcmd::RS)?;
        for _ in 0..100 {
            if host.read(0, op_base + op::USBSTS)? & usbsts::HCH != 0 {
                break;
            }
            sleep_until(now() + 1_000_000);
        }
    }
    let cmd = host.read(0, op_base + op::USBCMD)?;
    host.write(0, op_base + op::USBCMD, cmd | usbcmd::HCRST)?;
    for _ in 0..200 {
        let c = host.read(0, op_base + op::USBCMD)?;
        let s = host.read(0, op_base + op::USBSTS)?;
        if c & usbcmd::HCRST == 0 && s & usbsts::CNR == 0 {
            return Ok(());
        }
        sleep_until(now() + 1_000_000);
    }
    Err(6)
}

fn write64(host: &UsbHost, offset: u64, value: u64) -> Result<(), u64> {
    host.write(0, offset, value as u32)?;
    host.write(0, offset + 4, (value >> 32) as u32)
}

fn write_hex8(v: u32) {
    let mut buf = [0u8; 8];
    for i in 0..8 {
        let n = ((v >> (28 - i * 4)) & 0xf) as u8;
        buf[i] = if n < 10 { b'0' + n } else { b'a' + n - 10 };
    }
    write(&buf);
}

fn write_dec(mut v: u32) {
    if v == 0 {
        write(b"0");
        return;
    }
    let mut buf = [0u8; 10];
    let mut i = 10;
    while v != 0 {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
    }
    write(&buf[i..]);
}
