//! xHCI backend of `usbd` (qemu-xhci, VL805 register model) over the `Usb0` lease.
//!
//! [`Xhci::bring_up()`] resets the controller, programs the rings and powers the root ports.
//! [`StorageHost::attach()`] then takes connected ports one by one: port reset, Enable Slot, Address
//! Device, configuration. A hub stays configured. Its status change endpoint reports later
//! changes on its ports. The first Bulk-Only interface becomes the storage.
//!
//! A connection change on the port of the storage makes it gone. Every transfer wait then ends at
//! once. [`StorageHost::detach()`] frees the slot with Disable Slot.
//!
//! Limits: one hub, one hub tier, one storage device at a time.

use crate::enumerate::{self, CONFIG_BUF_LEN};
use crate::host::{ERR_GONE, Storage, StorageHost, retry_delay_ms};
use crate::irq::UsbIrq;
use crate::log::log_msd;
use tempori::driver::{Regs, UsbHost};
use tempori::dynamic::sleep_until;
use tempori::line::Line;
use tempori::process::now;
use tempori::write;
use tempori_usb::descriptor::{self, MsdInterface};
use tempori_usb::hc::{
    Completion, DIR_DEVICE_TO_HOST, DIR_HOST_TO_DEVICE, DeviceAddress, Endpoint, HostController,
    PortId, SetupPacket, TransferStatus,
};
use tempori_usb::hub::{
    CLASS_HUB, DESCRIPTOR_TYPE_HUB, HubDescriptor, HubRequest, PortFeature, PortStatus,
    route_string, status_change_len,
};
use tempori_usb::irq::{WaitError, complete_with};
use tempori_usb::msc::{BulkTransport, DataDir, XferError};
use tempori_usb::port::take_changes;
use tempori_usb::xhci::ext_caps::{Protocol, ProtocolTable};
use tempori_usb::xhci::ring::{EventRing, ProducerRing};
use tempori_usb::xhci::{
    ErstEntry, RING_TRBS, Trb, cap, context_size_64, crcr, dci, doorbell_offset, ep_type,
    interrupt_interval, max_ports, max_scratchpads, max_slots, op, pool, portsc, portsc_offset, rt,
    trb_cc, trb_type, usbcmd, usbsts, xecp_offset, xfer_off,
};

/// Highest hub port a one-tier route string can name (four bits per tier).
const MAX_ROUTE_PORT: u8 = 15;
/// `IMAN` Interrupt Enable and Interrupt Pending (RW1C) bits.
const IMAN_IE: u32 = 1 << 1;
const IMAN_IP: u32 = 1;
/// Longest wait for a controller event. The IRQ wakes the wait earlier. This is a watchdog only.
const WATCHDOG_NS: u64 = 2_000_000_000;
const REQ_SET_CONFIGURATION: u8 = 9;
const REQ_CLEAR_FEATURE: u8 = 1;
const REQ_BOT_RESET: u8 = 0xff;
const REQ_TYPE_CLASS: u8 = 0x20;
const REQ_RECIPIENT_INTERFACE: u8 = 0x01;
const REQ_RECIPIENT_ENDPOINT: u8 = 0x02;
const FEATURE_ENDPOINT_HALT: u16 = 0;
/// Device Context Index of EP0.
const CONTROL_DCI: u8 = 1;
/// `PORTSC` change bits (RW1C).
const PORT_CHANGES: u32 =
    portsc::CSC | portsc::PEC | portsc::WRC | portsc::OCC | portsc::PRC | portsc::PLC | portsc::CEC;
/// Endpoint Context state Halted (xHCI §6.2.3.2).
const EP_STATE_HALTED: u32 = 2;
/// Class | Device | Device-to-host for hub GET_DESCRIPTOR / GET_STATUS.
const RT_HUB_IN: u8 = DIR_DEVICE_TO_HOST | 0x20;
/// Class | Other | Host-to-device for hub SET/CLEAR_FEATURE(port).
const RT_HUB_PORT_OUT: u8 = DIR_HOST_TO_DEVICE | 0x20 | 0x03;
/// Class | Other | Device-to-host for hub GET_STATUS(port).
const RT_HUB_PORT_IN: u8 = DIR_DEVICE_TO_HOST | 0x20 | 0x03;
/// Class | Device | Host-to-device for hub CLEAR_FEATURE.
const RT_HUB_OUT: u8 = DIR_HOST_TO_DEVICE | 0x20;
/// Hub change features `C_HUB_LOCAL_POWER` and `C_HUB_OVER_CURRENT` (USB 2.0 Table 11-17).
const HUB_CHANGES: [u16; 2] = [0, 1];
/// USB 2.0 §7.1.7.3: the connection must be stable for 100 ms before the reset.
const DEBOUNCE_NS: u64 = 100_000_000;
/// Debounce intervals before a bouncing connection is given up.
const DEBOUNCE_TRIES: usize = 10;

/// One device slot with its context page and EP0 ring.
#[derive(Clone, Copy)]
struct Device {
    /// 0 when no slot is allocated.
    slot_id: u8,
    dev_ctx_off: usize,
    ep0_ring_off: usize,
    ep0: ProducerRing,
    root_port: u8,
    /// 0 for a device on a root port, else the hub port.
    route_string: u32,
    /// Slot Context speed ID.
    speed: u32,
    addressed: bool,
}

impl Device {
    const NONE: Self = Self {
        slot_id: 0,
        dev_ctx_off: pool::DEV_CTX_OFF,
        ep0_ring_off: pool::EP0_RING_OFF,
        ep0: ProducerRing::new(RING_TRBS),
        root_port: 0,
        route_string: 0,
        speed: 0,
        addressed: false,
    };
}

/// The configured hub. It keeps its slot while it is connected.
#[derive(Clone, Copy)]
struct Hub {
    dev: Device,
    ports: u8,
    status_in: descriptor::Endpoint,
    status_ring: ProducerRing,
    /// A transfer waits on the status change endpoint.
    armed: bool,
    /// Status change bits that wait for service: bit 0 is the hub, bit `n` is port `n`.
    changed: u16,
    /// Ports with a connection that waits for enumeration.
    pending: u16,
}

/// Bus position of the device under enumeration or in use.
#[derive(Clone, Copy, Eq, PartialEq)]
struct Place {
    port: u8,
    /// 0 for a device on the root port.
    hub_port: u8,
}

/// xHCI HostController with DMA pool state for rings and BOT buffers.
pub struct Xhci {
    irq: UsbIrq,
    regs: Regs,
    pool_va: *mut u8,
    op_base: u64,
    rt_base: u64,
    db_base: u64,
    max_ports: u8,
    ctx64: bool,
    cmd: ProducerRing,
    events: EventRing,
    /// Bus address of the event ring segment.
    evt_bus: u64,
    ep_out: ProducerRing,
    ep_in: ProducerRing,
    /// Device that receives control transfers.
    dev: Device,
    hub: Option<Hub>,
    /// The hub lost its connection or stopped answering.
    hub_gone: bool,
    target: Option<Place>,
    /// The connection at `target` changed. The device there is lost.
    gone: bool,
    /// Every change that the hub reports for the target port means a lost device. Off during the
    /// port reset, which causes changes itself.
    hub_watch: bool,
    /// Bulk-Only interface parsed from the configuration descriptor.
    msd: Option<MsdInterface>,
    /// The configured storage device.
    storage: Option<Storage>,
    /// Root port ranges from the Supported Protocol capabilities.
    ports: ProtocolTable,
    /// Bit `n` is set while root port `n` has a connection that waits for enumeration.
    pending: u64,
    /// `bDeviceClass` of the device under enumeration (0 until read).
    device_class: u8,
}

impl Xhci {
    /// Halts and resets the controller, programs the rings, sets Run and powers the root ports.
    ///
    /// `pool_va` must be the mapped `USB_POOL_PAGES` object already pinned by
    /// [`UsbHost::bind`]. Pool layout: [`tempori_usb::xhci::pool`].
    pub fn bring_up(host: UsbHost, regs: Regs, pool_va: *mut u8) -> Result<Self, u64> {
        let cap0 = regs.read32(cap::CAPLENGTH);
        let hcs1 = regs.read32(cap::HCSPARAMS1);
        let hcs2 = regs.read32(cap::HCSPARAMS2);
        let hcc1 = regs.read32(cap::HCCPARAMS1);
        let db_off = regs.read32(cap::DBOFF) as u64 & !0x3;
        let rts_off = regs.read32(cap::RTSOFF) as u64 & !0x1f;
        let cap_len = (cap0 & 0xff) as u64;
        let op_base = cap_len;
        let rt_base = rts_off;
        let db_base = db_off;
        let slots = max_slots(hcs1);
        let ports = max_ports(hcs1) as u8;
        let scratch = max_scratchpads(hcs2);
        let ctx64 = context_size_64(hcc1);

        write(
            Line::new(b"usbd: xhci caps caplen=0x")
                .hex(cap_len as u32, 8)
                .text(b" slots=")
                .dec(u64::from(slots))
                .text(b" ports=")
                .dec(u64::from(ports))
                .bytes(),
        );

        halt_and_reset(&regs, op_base)?;

        let pagesize = regs.read32(op_base + op::PAGESIZE);
        if pagesize & 1 == 0 {
            write(b"usbd: xhci pagesize unsupported\n");
            return Err(5);
        }

        unsafe {
            core::ptr::write_bytes(pool_va.add(pool::DCBAA_OFF), 0, 0x1000);
            core::ptr::write_bytes(pool_va.add(pool::CMD_RING_OFF), 0, 0x1000);
            core::ptr::write_bytes(pool_va.add(pool::EVT_RING_OFF), 0, 0x1000);
            core::ptr::write_bytes(pool_va.add(pool::ERST_OFF), 0, 0x1000);
        }

        if scratch > 0 {
            // Keep controller-requested pages after all device and hub rings.
            let start = pool::HUB_STATUS_RING_OFF + 4096;
            if !cfg!(usb_discovery) || scratch as usize > crate::DISCOVERY_PAGES - start / 4096 - 1
            {
                return Err(5);
            }
            write(
                Line::new(b"usbd: scratch pages=")
                    .dec(scratch as u64)
                    .bytes(),
            );
            let table = host.bus_addr(start, 4096)?;
            for i in 0..scratch as usize {
                let addr = host.bus_addr(start + (1 + i) * 4096, 4096)?;
                unsafe {
                    (pool_va.add(start) as *mut u64).add(i).write_volatile(addr);
                }
            }
            unsafe {
                (pool_va.add(pool::DCBAA_OFF) as *mut u64).write_volatile(table);
            }
        }

        let dcbaap = host.bus_addr(pool::DCBAA_OFF, 4096)?;
        write64(&regs, op_base + op::DCBAAP, dcbaap)?;

        let cmd_bus = host.bus_addr(pool::CMD_RING_OFF, 4096)?;
        write64(&regs, op_base + op::CRCR, cmd_bus | crcr::RCS)?;

        let evt_bus = host.bus_addr(pool::EVT_RING_OFF, 4096)?;
        let erst_bus = host.bus_addr(pool::ERST_OFF, 4096)?;
        let erst = ErstEntry::new(evt_bus, RING_TRBS as u32);
        unsafe {
            let p = pool_va.add(pool::ERST_OFF) as *mut ErstEntry;
            p.write_volatile(erst);
        }
        regs.write32(rt_base + rt::ERSTSZ, 1);
        write64(&regs, rt_base + rt::ERSTBA, erst_bus)?;
        write64(&regs, rt_base + rt::ERDP, evt_bus)?;

        let max_slots_en = if slots == 0 { 1 } else { slots };
        regs.write32(op_base + op::CONFIG, max_slots_en);

        // Interrupter 0: no moderation, IRQ enabled; clear a stale pending bit (RW1C).
        regs.write32(rt_base + rt::IMOD, 0);
        regs.write32(rt_base + rt::IMAN, IMAN_IE | IMAN_IP);
        let cmd = regs.read32(op_base + op::USBCMD);
        regs.write32(op_base + op::USBCMD, cmd | usbcmd::INTE | usbcmd::RS);

        let mut ran = false;
        for _ in 0..100 {
            let sts = regs.read32(op_base + op::USBSTS);
            if sts & usbsts::HCH == 0 {
                ran = true;
                break;
            }
            // xHCI §5.4.1: HCH clears within 16 ms after Run (register wait, no IRQ).
            sleep_until(now() + 1_000_000);
        }
        if !ran {
            write(b"usbd: xhci run failed (still halted)\n");
            return Err(6);
        }
        write(b"usbd: xhci run\n");

        let xecp = xecp_offset(hcc1).ok_or_else(|| {
            write(b"usbd: xhci no extended capabilities\n");
            5u64
        })?;
        let ports_table = ProtocolTable::parse(xecp, |off| regs.read32(off));
        write_port_ranges(&ports_table);

        let mut xhci = Self {
            irq: UsbIrq::new(host),
            regs,
            pool_va,
            op_base,
            rt_base,
            db_base,
            max_ports: ports,
            ctx64,
            cmd: ProducerRing::new(RING_TRBS),
            events: EventRing::new(RING_TRBS),
            evt_bus,
            ep_out: ProducerRing::new(RING_TRBS),
            ep_in: ProducerRing::new(RING_TRBS),
            dev: Device::NONE,
            hub: None,
            hub_gone: false,
            target: None,
            gone: false,
            hub_watch: false,
            msd: None,
            storage: None,
            ports: ports_table,
            pending: 0,
            device_class: 0,
        };
        xhci.scan_ports();
        Ok(xhci)
    }

    /// Powers every root port and waits for the first connection. The wait is bounded: a later
    /// connection arrives as a Port Status Change event.
    fn scan_ports(&mut self) {
        let deadline = now() + WATCHDOG_NS;
        for port in 1..=self.max_ports {
            if self.ports.protocol_of(port).is_none() {
                continue;
            }
            let off = portsc_offset(self.op_base, port);
            let psc = self.regs.read32(off);
            if psc & portsc::PP == 0 {
                self.regs
                    .write32(off, (psc & portsc::PRESERVE) | portsc::PP);
            }
            // A connection from before the start may carry no change bit.
            if psc & portsc::CCS != 0 {
                self.pending |= port_bit(port);
            }
        }
        self.drain_events();
        while self.pending == 0 {
            if self.next_event(deadline).is_err() {
                write(b"usbd: xhci no connected port\n");
                return;
            }
        }
    }

    /// Clears the change bits of root `port` and records a changed connection.
    fn on_port_change(&mut self, port: u8) {
        if port == 0 || port > self.max_ports {
            return;
        }
        let off = portsc_offset(self.op_base, port);
        let port_state = take_changes(
            PORT_CHANGES,
            || self.regs.read32(off),
            |psc| {
                let clear = psc & (portsc::PRESERVE | PORT_CHANGES);
                self.regs.write32(off, clear);
            },
        );
        let connected = port_state.status & portsc::CCS != 0;
        if connected && port_state.changes & portsc::CSC == 0 {
            return;
        }
        if connected {
            self.pending |= port_bit(port);
        } else {
            self.pending &= !port_bit(port);
        }
        if self.target.is_some_and(|t| t.port == port) {
            self.gone = true;
        }
        if self.hub.is_some_and(|h| h.dev.root_port == port) {
            self.hub_gone = true;
        }
    }

    /// Takes the completion of the hub status change transfer out of `ev`.
    fn on_hub_status(&mut self, ev: &Trb) {
        let Some(hub) = &mut self.hub else {
            return;
        };
        if ev.slot_id() != hub.dev.slot_id || ev.endpoint_id() != dci(hub.status_in.number, true) {
            return;
        }
        hub.armed = false;
        if !matches!(ev.completion_code(), trb_cc::SUCCESS | trb_cc::SHORT_PACKET) {
            self.hub_failed();
            return;
        }
        let report = unsafe {
            let at = self.pool_va.add(pool::XFER_BUF_OFF + xfer_off::HUB_STATUS);
            u16::from_le_bytes([at.read_volatile(), at.add(1).read_volatile()])
        };
        hub.changed |= report;
        let root = hub.dev.root_port;
        if self.hub_watch
            && self
                .target
                .is_some_and(|t| t.port == root && report >> t.hub_port & 1 != 0)
        {
            self.gone = true;
        }
        // A change on another port can arrive in the middle of a transfer. The target must stay
        // watched. The hub repeats a change until `service_hub` clears it, once per interval.
        if self.hub_watch && self.arm_hub_status().is_err() {
            self.hub_failed();
        }
    }

    /// Gives up on a hub that no longer answers. A hub that is still connected is enumerated again.
    fn hub_failed(&mut self) {
        let Some(hub) = self.hub else {
            return;
        };
        let root = hub.dev.root_port;
        write(b"usbd: xhci hub failed\n");
        self.hub_gone = true;
        if self.behind_hub() {
            self.gone = true;
        }
        if self.regs.read32(portsc_offset(self.op_base, root)) & portsc::CCS != 0 {
            self.pending |= port_bit(root);
        }
    }

    /// Indicates whether the target sits on a hub port.
    fn behind_hub(&self) -> bool {
        self.target.is_some_and(|t| t.hub_port != 0)
    }

    /// Indicates whether the active device lost its connection.
    fn dev_gone(&self) -> bool {
        match self.hub {
            Some(hub) if hub.dev.slot_id == self.dev.slot_id => self.hub_gone,
            _ => self.gone,
        }
    }

    /// Runs `f` with the hub as the active device.
    fn on_hub<R>(&mut self, f: impl FnOnce(&mut Self) -> Result<R, u64>) -> Result<R, u64> {
        let hub = self.hub.ok_or(ERR_GONE)?;
        let active = core::mem::replace(&mut self.dev, hub.dev);
        let result = f(self);
        let hub_dev = core::mem::replace(&mut self.dev, active);
        if let Some(hub) = &mut self.hub {
            hub.dev = hub_dev;
        }
        result
    }

    /// Reads and clears reported hub changes, then waits for the next report.
    fn service_hub(&mut self) {
        let Some(hub) = &mut self.hub else {
            return;
        };
        if self.hub_gone || hub.armed && hub.changed == 0 {
            return;
        }
        let changed = core::mem::take(&mut hub.changed);
        let ports = hub.ports;
        let result = self.on_hub(|x| {
            if changed & 1 != 0 {
                for feature in HUB_CHANGES {
                    x.hub_request(RT_HUB_OUT, HubRequest::ClearFeature, feature, 0)?;
                }
            }
            for port in (1..=ports).filter(|port| changed >> port & 1 != 0) {
                x.on_hub_port_change(port)?;
            }
            Ok(())
        });
        // The endpoint repeats a change until it is cleared, so arm it last.
        if result.and_then(|()| self.arm_hub_status()).is_err() {
            self.hub_failed();
        }
    }

    /// Clears the changes of hub `port` and records a changed connection. The hub is active.
    fn on_hub_port_change(&mut self, port: u8) -> Result<(), u64> {
        let st = self.hub_take_port_status(port)?;
        let lost = self.gone && self.target.is_some_and(|t| t.hub_port == port);
        if (lost || st.connection_changed() || !st.connected())
            && let Some(hub) = &mut self.hub
        {
            if st.connected() {
                hub.pending |= 1 << port;
            } else {
                hub.pending &= !(1 << port);
            }
        }
        Ok(())
    }

    /// Reads the status of hub `port` and clears its change bits. The hub is active.
    ///
    /// The result has every change bit that was set and a status that is not older.
    fn hub_take_port_status(&mut self, port: u8) -> Result<PortStatus, u64> {
        let mut st = self.hub_get_port_status(port)?;
        let mut changes = 0;
        for _ in 0..DEBOUNCE_TRIES {
            if st.w_port_change == 0 {
                break;
            }
            changes |= st.w_port_change;
            for feature in st.change_features() {
                self.hub_clear_port_feature(port, feature)?;
            }
            // The port can change between the read and the clear. That change sets no new bit.
            st = self.hub_get_port_status(port)?;
        }
        st.w_port_change = changes;
        Ok(st)
    }

    /// Queues one transfer on the status change endpoint of the hub.
    fn arm_hub_status(&mut self) -> Result<(), u64> {
        let Some(hub) = self.hub.filter(|h| !h.armed) else {
            return Ok(());
        };
        let page = self.irq.host.bus_addr(pool::XFER_BUF_OFF, 4096)?;
        unsafe {
            let at = self.pool_va.add(pool::XFER_BUF_OFF + xfer_off::HUB_STATUS);
            (at as *mut u16).write_volatile(0);
        }
        let trb = Trb::normal(
            page + xfer_off::HUB_STATUS as u64,
            status_change_len(hub.ports) as u32,
            hub.status_ring.cycle(),
            true,
        );
        let bus = self.irq.host.bus_addr(pool::HUB_STATUS_RING_OFF, 4096)?;
        let slots = self.ring_slots(pool::HUB_STATUS_RING_OFF);
        if let Some(hub) = &mut self.hub {
            hub.status_ring.push(slots, trb, bus);
            hub.armed = true;
        }
        self.doorbell(hub.dev.slot_id, dci(hub.status_in.number, true))
    }

    /// Frees the slot of a hub that is gone.
    fn drop_gone_hub(&mut self) {
        if core::mem::take(&mut self.hub_gone)
            && let Some(hub) = self.hub.take()
        {
            write(b"usbd: xhci hub removed\n");
            self.disable_slot(hub.dev);
        }
    }

    /// Runs Disable Slot for `dev`. The controller stops using its contexts and rings.
    fn disable_slot(&mut self, dev: Device) {
        if dev.slot_id == 0 {
            return;
        }
        let trb = Trb::disable_slot(dev.slot_id, self.cmd.cycle());
        if self.command_ok(trb).is_err() {
            write(b"usbd: xhci Disable Slot failed\n");
        }
        unsafe {
            let dcbaa = self.pool_va.add(pool::DCBAA_OFF) as *mut u64;
            dcbaa.add(usize::from(dev.slot_id)).write_volatile(0);
        }
    }

    /// Context page and EP0 ring for the next device. The hub keeps the first set.
    fn free_pages(&self) -> (usize, usize) {
        if self.hub.is_some() {
            (pool::DEV_CTX2_OFF, pool::EP0_RING2_OFF)
        } else {
            (pool::DEV_CTX_OFF, pool::EP0_RING_OFF)
        }
    }

    /// Enumerates the next connected port. Returns `None` when no port waits.
    ///
    /// `Ok(true)` means that the storage is configured.
    fn attach_next(&mut self) -> Option<Result<bool, u64>> {
        if self.pending != 0 {
            let port = self.pending.trailing_zeros() as u8;
            self.pending &= self.pending - 1;
            return Some(self.attach_root(port).inspect_err(|&e| {
                self.log_skipped(b"usbd: xhci port ", port, e);
            }));
        }
        let hub = self.hub.as_mut().filter(|h| h.pending != 0)?;
        let port = hub.pending.trailing_zeros() as u8;
        hub.pending &= hub.pending - 1;
        Some(self.attach_hub_port(port).map(|()| true).inspect_err(|&e| {
            self.log_skipped(b"usbd: xhci hub port ", port, e);
        }))
    }

    fn log_skipped(&self, what: &[u8], port: u8, e: u64) {
        write(
            Line::new(what)
                .dec(u64::from(port))
                .text(b" skipped class=0x")
                .hex(self.device_class.into(), 2)
                .text(b" err=")
                .dec(e)
                .bytes(),
        );
    }

    /// Makes the selected Bulk-Only interface the storage.
    fn finish_storage(&mut self) -> Result<(), u64> {
        write(b"usbd: xhci set_config\n");
        self.configure_msc_endpoints()?;
        write(b"usbd: xhci eps configured\n");
        self.storage = Some(Storage {
            backend: 1,
            speed: self.dev.speed as u8,
            port: self.dev.root_port,
            hub_port: (self.dev.route_string & 0xf) as u8,
        });
        Ok(())
    }

    /// Waits until the connection on root `port` is stable.
    fn debounce_root(&mut self, port: u8) -> Result<(), u64> {
        // A connection from before Run sets its change bit without an event, so read the port.
        self.on_port_change(port);
        for _ in 0..DEBOUNCE_TRIES {
            self.gone = false;
            sleep_until(now() + DEBOUNCE_NS);
            self.drain_events();
            if !self.gone {
                self.pending &= !port_bit(port);
                return Ok(());
            }
            if self.regs.read32(portsc_offset(self.op_base, port)) & portsc::CCS == 0 {
                break;
            }
        }
        Err(ERR_GONE)
    }

    /// Enumerates the device on root `port`. `Ok(true)` means storage, `Ok(false)` means a hub.
    fn attach_root(&mut self, port: u8) -> Result<bool, u64> {
        self.device_class = 0;
        self.target = Some(Place { port, hub_port: 0 });
        self.debounce_root(port)?;
        self.attach_port(port)?;
        write(
            Line::new(b"usbd: xhci port PED on=")
                .dec(u64::from(port))
                .bytes(),
        );

        let psc = self.regs.read32(portsc_offset(self.op_base, port));
        let speed = portsc::speed(psc);
        if speed == 0 {
            write(b"usbd: xhci port speed unknown\n");
            return Err(6);
        }

        self.enable_and_address(port, 0, speed)?;
        write(
            Line::new(b"usbd: xhci addressed slot=")
                .dec(u64::from(self.dev.slot_id))
                .bytes(),
        );

        let device = enumerate::read_device(self, DeviceAddress(self.dev.slot_id))?;
        self.device_class = device.class;
        write(
            Line::new(b"usbd: xhci root class=0x")
                .hex(device.class as u32, 8)
                .bytes(),
        );

        if device.class == CLASS_HUB {
            write(b"usbd: xhci hub path\n");
            self.attach_hub()?;
            return Ok(false);
        }
        self.select_msd()?;
        self.finish_storage()?;
        Ok(true)
    }

    /// USB2 port: port reset. USB3 port: wait for link training, reset only if it stays down.
    fn attach_port(&mut self, port: u8) -> Result<(), u64> {
        if self.ports.protocol_of(port) == Some(Protocol::Usb3) {
            let off = portsc_offset(self.op_base, port);
            for _ in 0..100 {
                let psc = self.regs.read32(off);
                if psc & portsc::CCS != 0 && psc & portsc::PED != 0 {
                    return Ok(());
                }
                // USB 3.2 §7.5.4: link training to U0 posts no event on every controller; poll PORTSC.
                sleep_until(now() + 1_000_000);
            }
        }
        self.port_reset(PortId(port))
    }

    /// Reads the configuration, finds the Bulk-Only interface and selects its configuration.
    fn select_msd(&mut self) -> Result<(), u64> {
        let mut config = [0u8; CONFIG_BUF_LEN];
        let len = enumerate::read_config(self, DeviceAddress(self.dev.slot_id), &mut config)?;
        let msd = descriptor::find_msd_bot(&config[..len]).map_err(|_| {
            write(b"usbd: xhci no Bulk-Only interface\n");
            6u64
        })?;
        log_msd(&msd);
        self.set_configuration(msd.config_value as u16)?;
        self.msd = Some(msd);
        Ok(())
    }

    /// Configures the active device as the hub, powers its ports and looks for connected ones.
    fn attach_hub(&mut self) -> Result<(), u64> {
        if self.hub.is_some() {
            write(b"usbd: xhci second hub not supported\n");
            return Err(6);
        }
        let mut hub_desc_buf = [0u8; HubDescriptor::FIXED_LEN];
        self.get_hub_descriptor(&mut hub_desc_buf)?;
        let hub_desc = HubDescriptor::decode_fixed(&hub_desc_buf)?;
        write(
            Line::new(b"usbd: xhci hub ports=")
                .dec(u64::from(hub_desc.b_nbr_ports))
                .bytes(),
        );

        let mut config = [0u8; CONFIG_BUF_LEN];
        let len = enumerate::read_config(self, DeviceAddress(self.dev.slot_id), &mut config)?;
        let interface = descriptor::find_hub(&config[..len]).map_err(|_| {
            write(b"usbd: xhci hub config invalid\n");
            6u64
        })?;
        self.set_configuration(interface.config_value as u16)?;
        self.configure_hub_slot(hub_desc.b_nbr_ports, &interface.status_in)?;

        // The route string holds four bits per tier, so ports above 15 are unreachable.
        let ports = hub_desc.b_nbr_ports.min(MAX_ROUTE_PORT);
        for port in 1..=ports {
            self.hub_set_port_feature(port, PortFeature::Power)?;
        }
        // bPwrOn2PwrGood is in 2 ms units; give QEMU a generous settle.
        let settle_ms = (hub_desc.b_pwr_on_2_pwr_good as u64)
            .saturating_mul(2)
            .max(50);
        // USB 2.0 §11.11: hub bPwrOn2PwrGood settle after port power.
        sleep_until(now() + settle_ms * 1_000_000);

        let mut pending = 0u16;
        for _ in 0..40 {
            for port in 1..=ports {
                if self.hub_get_port_status(port)?.connected() {
                    pending |= 1 << port;
                }
            }
            if pending != 0 {
                break;
            }
            // USB 2.0 §7.1.7.3: a device may take 100 ms after port power to connect. A later
            // connection arrives through the status change endpoint.
            sleep_until(now() + 5_000_000);
        }
        if pending == 0 {
            write(b"usbd: xhci hub has no connected port\n");
        }
        if self.gone {
            return Err(ERR_GONE);
        }
        self.hub = Some(Hub {
            dev: core::mem::replace(&mut self.dev, Device::NONE),
            ports,
            status_in: interface.status_in,
            status_ring: ProducerRing::new(RING_TRBS),
            armed: false,
            changed: 0,
            pending,
        });
        self.target = None;
        Ok(())
    }

    /// Waits until the connection on hub `port` is stable. The hub is active.
    fn debounce_hub_port(&mut self, port: u8) -> Result<(), u64> {
        self.hub_take_port_status(port)?;
        for _ in 0..DEBOUNCE_TRIES {
            sleep_until(now() + DEBOUNCE_NS);
            let st = self.hub_take_port_status(port)?;
            if !st.connected() {
                break;
            }
            if !st.connection_changed() {
                return Ok(());
            }
        }
        Err(ERR_GONE)
    }

    /// Resets hub `port` and returns the speed ID of the device. The hub is active.
    fn reset_hub_port(&mut self, port: u8) -> Result<u32, u64> {
        self.hub_set_port_feature(port, PortFeature::Reset)?;
        for _ in 0..200 {
            let st = self.hub_get_port_status(port)?;
            let resetting = st.w_port_status & tempori_usb::hub::port_status::RESET != 0;
            if st.enabled() && !resetting {
                let st = self.hub_take_port_status(port)?;
                if !st.connection_changed() {
                    return Ok(st.xhci_speed());
                }
                // Another device sits there now. It gets its own enumeration.
                if st.connected()
                    && let Some(hub) = &mut self.hub
                {
                    hub.pending |= 1 << port;
                }
                return Err(ERR_GONE);
            }
            if !st.connected() {
                return Err(ERR_GONE);
            }
            // USB 2.0 §7.1.7.5: TDRSTR, hold hub port reset for at least 50 ms.
            sleep_until(now() + 5_000_000);
        }
        write(b"usbd: xhci hub port reset failed\n");
        Err(6)
    }

    /// Enumerates the storage device on hub `port`.
    fn attach_hub_port(&mut self, port: u8) -> Result<(), u64> {
        let root_port = self.hub.ok_or(ERR_GONE)?.dev.root_port;
        self.device_class = 0;
        self.gone = false;
        self.target = Some(Place {
            port: root_port,
            hub_port: port,
        });
        let speed = self.on_hub(|x| {
            x.debounce_hub_port(port)?;
            x.reset_hub_port(port)
        })?;
        write(
            Line::new(b"usbd: xhci hub port enabled speed=")
                .dec(u64::from(speed))
                .bytes(),
        );
        // The reset changes are cleared. From here a change on the port means a lost device.
        if let Some(hub) = &mut self.hub {
            hub.changed &= !(1 << port);
            hub.pending &= !(1 << port);
        }
        self.arm_hub_status()?;
        self.hub_watch = true;

        self.enable_and_address(root_port, route_string(&[port]).ok_or(3u64)?, speed)?;
        write(
            Line::new(b"usbd: xhci msc behind hub slot=")
                .dec(u64::from(self.dev.slot_id))
                .text(b" route=0x")
                .hex(self.dev.route_string, 8)
                .bytes(),
        );
        let device = enumerate::read_device(self, DeviceAddress(self.dev.slot_id))?;
        self.device_class = device.class;
        self.select_msd()?;
        self.finish_storage()
    }

    /// Allocates a slot for the target, makes it the active device and addresses it.
    fn enable_and_address(
        &mut self,
        root_port: u8,
        route_string: u32,
        speed: u32,
    ) -> Result<(), u64> {
        let (dev_ctx_off, ep0_ring_off) = self.free_pages();
        // Drain any port-status events from the reset.
        self.drain_events();

        self.enqueue_cmd(Trb::enable_slot(self.cmd.cycle()))?;
        self.doorbell(0, 0)?;
        let ev = self.wait_cmd_completion()?;
        if ev.completion_code() != trb_cc::SUCCESS {
            write(
                Line::new(b"usbd: xhci Enable Slot cc=")
                    .dec(u64::from(ev.completion_code()))
                    .bytes(),
            );
            return Err(6);
        }
        let slot = ev.slot_id();
        if slot == 0 {
            return Err(6);
        }

        self.dev = Device {
            slot_id: slot,
            dev_ctx_off,
            ep0_ring_off,
            ep0: ProducerRing::new(RING_TRBS),
            root_port,
            route_string,
            speed,
            addressed: false,
        };
        self.clear_ring(ep0_ring_off);
        self.build_address_input(speed, root_port, route_string, ep0_ring_off)?;

        let input_bus = self.irq.host.bus_addr(pool::INPUT_CTX_OFF, 4096)?;
        let dev_bus = self.irq.host.bus_addr(dev_ctx_off, 4096)?;
        unsafe {
            let dcbaa = self.pool_va.add(pool::DCBAA_OFF) as *mut u64;
            dcbaa.add(slot as usize).write_volatile(dev_bus);
            core::ptr::write_bytes(self.pool_va.add(dev_ctx_off), 0, 0x1000);
        }

        self.enqueue_cmd(Trb::address_device(input_bus, slot, self.cmd.cycle()))?;
        self.doorbell(0, 0)?;
        let ev = self.wait_cmd_completion()?;
        if ev.completion_code() != trb_cc::SUCCESS {
            write(
                Line::new(b"usbd: xhci Address Device cc=")
                    .dec(u64::from(ev.completion_code()))
                    .bytes(),
            );
            return Err(6);
        }
        self.dev.addressed = true;
        self.sync_ep0_max_packet(speed)
    }

    /// Reads the real EP0 packet size and corrects the slot with Evaluate Context.
    ///
    /// Address Device used the speed default (xHCI §4.3.5). The device descriptor holds the
    /// value that the device actually uses.
    fn sync_ep0_max_packet(&mut self, speed: u32) -> Result<(), u64> {
        let default = default_ep0_mps(speed);
        let actual = enumerate::read_ep0_max_packet(self, DeviceAddress(self.dev.slot_id))?;
        if actual == default {
            return Ok(());
        }
        write(
            Line::new(b"usbd: xhci ep0 mps ")
                .dec(u64::from(default))
                .text(b" -> ")
                .dec(u64::from(actual))
                .bytes(),
        );
        let cs = self.ctx_stride();
        unsafe {
            core::ptr::write_bytes(self.pool_va.add(pool::INPUT_CTX_OFF), 0, 0x1000);
        }
        self.write_ctx_u32(pool::INPUT_CTX_OFF, 0, 0)?;
        self.write_ctx_u32(pool::INPUT_CTX_OFF, 4, 1 << 1)?;
        let ep0_off = pool::INPUT_CTX_OFF + 2 * cs;
        let dw1 = (3 << 1) | (ep_type::CONTROL << 3) | ((actual as u32) << 16);
        self.write_ctx_u32(ep0_off, 4, dw1)?;
        let input_bus = self.irq.host.bus_addr(pool::INPUT_CTX_OFF, 4096)?;
        self.enqueue_cmd(Trb::evaluate_context(
            input_bus,
            self.dev.slot_id,
            self.cmd.cycle(),
        ))?;
        self.doorbell(0, 0)?;
        let ev = self.wait_cmd_completion()?;
        if ev.completion_code() != trb_cc::SUCCESS {
            // Keep the speed default. QEMU accepts it; a real device with another size would not.
            write(
                Line::new(b"usbd: xhci Evaluate Context cc=")
                    .dec(u64::from(ev.completion_code()))
                    .text(b" (keeping default ep0 mps)")
                    .bytes(),
            );
        }
        Ok(())
    }

    fn build_address_input(
        &mut self,
        speed: u32,
        root_port: u8,
        route_string: u32,
        ep0_ring_off: usize,
    ) -> Result<(), u64> {
        let cs = self.ctx_stride();
        unsafe {
            core::ptr::write_bytes(self.pool_va.add(pool::INPUT_CTX_OFF), 0, 0x1000);
        }
        // Input Control: Add Slot + EP0.
        self.write_ctx_u32(pool::INPUT_CTX_OFF, 0, 0)?; // Drop
        self.write_ctx_u32(pool::INPUT_CTX_OFF, 4, (1 << 0) | (1 << 1))?; // Add

        let slot_off = pool::INPUT_CTX_OFF + cs; // after Input Control Context
        // Slot Context: Route String, Context Entries=1, Speed, Root Hub Port.
        let dw0 = (route_string & 0xf_ffff) | (1u32 << 27) | ((speed & 0xf) << 20);
        let dw1 = (root_port as u32) << 16;
        self.write_ctx_u32(slot_off, 0, dw0)?;
        self.write_ctx_u32(slot_off, 4, dw1)?;

        let ep0_off = slot_off + cs;
        let ep0_bus = self.irq.host.bus_addr(ep0_ring_off, 4096)?;
        // EP0: Control Bi, CErr=3, Max Packet Size, dequeue | DCS=1.
        let ep_dw1 = (3 << 1) | (ep_type::CONTROL << 3) | ((default_ep0_mps(speed) as u32) << 16);
        self.write_ctx_u32(ep0_off, 0, 0)?;
        self.write_ctx_u32(ep0_off, 4, ep_dw1)?;
        self.write_ctx_u32(ep0_off, 8, (ep0_bus as u32) | 1)?; // DCS
        self.write_ctx_u32(ep0_off, 12, (ep0_bus >> 32) as u32)?;
        self.write_ctx_u32(ep0_off, 16, 8)?; // Average TRB Length
        Ok(())
    }

    /// Marks the slot as a hub and adds its status change endpoint.
    fn configure_hub_slot(
        &mut self,
        nbr_ports: u8,
        status_in: &descriptor::Endpoint,
    ) -> Result<(), u64> {
        self.clear_ring(pool::HUB_STATUS_RING_OFF);
        let cs = self.ctx_stride();
        unsafe {
            core::ptr::write_bytes(self.pool_va.add(pool::INPUT_CTX_OFF), 0, 0x1000);
        }
        // Add Slot (Hub + Number of Ports) and the endpoint; leave EP0 dequeue alone.
        let index = dci(status_in.number, true);
        self.write_ctx_u32(pool::INPUT_CTX_OFF, 0, 0)?;
        self.write_ctx_u32(pool::INPUT_CTX_OFF, 4, 1 | 1 << index)?;

        let slot_off = pool::INPUT_CTX_OFF + cs;
        // Hub=1 (bit 26), Context Entries, Speed, Route=0.
        let dw0 = (u32::from(index) << 27) | (1u32 << 26) | ((self.dev.speed & 0xf) << 20);
        let dw1 = ((self.dev.root_port as u32) << 16) | ((nbr_ports as u32) << 24);
        self.write_ctx_u32(slot_off, 0, dw0)?;
        self.write_ctx_u32(slot_off, 4, dw1)?;

        let ep_off = slot_off + cs * index as usize;
        let ring_bus = self.irq.host.bus_addr(pool::HUB_STATUS_RING_OFF, 4096)?;
        self.write_ep_ctx(ep_off, ep_type::INTERRUPT_IN, ring_bus, status_in)?;
        let interval = interrupt_interval(self.dev.speed, status_in.interval);
        self.write_ctx_u32(ep_off, 0, interval << 16)?;
        // Max ESIT Payload and Average TRB Length: one report per interval.
        let mps = u32::from(status_in.max_packet);
        self.write_ctx_u32(ep_off, 16, mps << 16 | mps)?;

        let input_bus = self.irq.host.bus_addr(pool::INPUT_CTX_OFF, 4096)?;
        self.enqueue_cmd(Trb::configure_endpoint(
            input_bus,
            self.dev.slot_id,
            self.cmd.cycle(),
        ))?;
        self.doorbell(0, 0)?;
        let ev = self.wait_cmd_completion()?;
        if ev.completion_code() != trb_cc::SUCCESS {
            write(
                Line::new(b"usbd: xhci Configure Hub cc=")
                    .dec(u64::from(ev.completion_code()))
                    .bytes(),
            );
            return Err(6);
        }
        write(b"usbd: xhci hub configured\n");
        Ok(())
    }

    fn configure_msc_endpoints(&mut self) -> Result<(), u64> {
        let msd = self.msd.ok_or(8u64)?;
        self.clear_ring(pool::EP_OUT_RING_OFF);
        self.clear_ring(pool::EP_IN_RING_OFF);
        self.ep_out = ProducerRing::new(RING_TRBS);
        self.ep_in = ProducerRing::new(RING_TRBS);

        let cs = self.ctx_stride();
        unsafe {
            core::ptr::write_bytes(self.pool_va.add(pool::INPUT_CTX_OFF), 0, 0x1000);
        }
        let dci_out = dci(msd.bulk_out.number, false);
        let dci_in = dci(msd.bulk_in.number, true);
        // Add Slot (update Context Entries) + bulk EPs; keep EP0.
        let add = (1 << 0) | (1 << dci_out) | (1 << dci_in);
        self.write_ctx_u32(pool::INPUT_CTX_OFF, 0, 0)?;
        self.write_ctx_u32(pool::INPUT_CTX_OFF, 4, add)?;

        let slot_off = pool::INPUT_CTX_OFF + cs;
        let entries = core::cmp::max(dci_out, dci_in) as u32;
        let speed = self.dev.speed;
        let dw0 = (self.dev.route_string & 0xf_ffff) | (entries << 27) | ((speed & 0xf) << 20);
        let dw1 = (self.dev.root_port as u32) << 16;
        self.write_ctx_u32(slot_off, 0, dw0)?;
        self.write_ctx_u32(slot_off, 4, dw1)?;

        let out_bus = self.irq.host.bus_addr(pool::EP_OUT_RING_OFF, 4096)?;
        let in_bus = self.irq.host.bus_addr(pool::EP_IN_RING_OFF, 4096)?;
        self.write_ep_ctx(
            slot_off + cs * dci_out as usize,
            ep_type::BULK_OUT,
            out_bus,
            &msd.bulk_out,
        )?;
        self.write_ep_ctx(
            slot_off + cs * dci_in as usize,
            ep_type::BULK_IN,
            in_bus,
            &msd.bulk_in,
        )?;

        let input_bus = self.irq.host.bus_addr(pool::INPUT_CTX_OFF, 4096)?;
        self.enqueue_cmd(Trb::configure_endpoint(
            input_bus,
            self.dev.slot_id,
            self.cmd.cycle(),
        ))?;
        self.doorbell(0, 0)?;
        let ev = self.wait_cmd_completion()?;
        if ev.completion_code() != trb_cc::SUCCESS {
            write(
                Line::new(b"usbd: xhci Configure Endpoint cc=")
                    .dec(u64::from(ev.completion_code()))
                    .bytes(),
            );
            return Err(6);
        }
        Ok(())
    }

    fn get_hub_descriptor(&mut self, buf: &mut [u8]) -> Result<(), u64> {
        let setup = SetupPacket {
            bm_request_type: RT_HUB_IN,
            b_request: HubRequest::GetDescriptor as u8,
            w_value: (DESCRIPTOR_TYPE_HUB as u16) << 8,
            w_index: 0,
            w_length: buf.len() as u16,
        };
        self.control(DeviceAddress(self.dev.slot_id), &setup, buf)?;
        Ok(())
    }

    fn set_configuration(&mut self, config: u16) -> Result<(), u64> {
        let setup = SetupPacket {
            bm_request_type: DIR_HOST_TO_DEVICE,
            b_request: REQ_SET_CONFIGURATION,
            w_value: config,
            w_index: 0,
            w_length: 0,
        };
        let mut empty: [u8; 0] = [];
        self.control(DeviceAddress(self.dev.slot_id), &setup, &mut empty)?;
        Ok(())
    }

    /// Sends a hub class request without data. The hub is active.
    fn hub_request(
        &mut self,
        bm_request_type: u8,
        request: HubRequest,
        w_value: u16,
        w_index: u16,
    ) -> Result<(), u64> {
        let setup = SetupPacket {
            bm_request_type,
            b_request: request as u8,
            w_value,
            w_index,
            w_length: 0,
        };
        self.control(DeviceAddress(self.dev.slot_id), &setup, &mut [])?;
        Ok(())
    }

    fn hub_set_port_feature(&mut self, port: u8, feature: PortFeature) -> Result<(), u64> {
        let request = HubRequest::SetFeature;
        self.hub_request(RT_HUB_PORT_OUT, request, feature as u16, port.into())
    }

    fn hub_clear_port_feature(&mut self, port: u8, feature: PortFeature) -> Result<(), u64> {
        let request = HubRequest::ClearFeature;
        self.hub_request(RT_HUB_PORT_OUT, request, feature as u16, port.into())
    }

    fn hub_get_port_status(&mut self, port: u8) -> Result<PortStatus, u64> {
        let mut buf = [0u8; PortStatus::LEN];
        let setup = SetupPacket {
            bm_request_type: RT_HUB_PORT_IN,
            b_request: HubRequest::GetStatus as u8,
            w_value: 0,
            w_index: port as u16,
            w_length: PortStatus::LEN as u16,
        };
        self.control(DeviceAddress(self.dev.slot_id), &setup, &mut buf)?;
        Ok(PortStatus::decode(&buf))
    }

    fn write_ep_ctx(
        &mut self,
        off: usize,
        ty: u32,
        ring_bus: u64,
        ep: &descriptor::Endpoint,
    ) -> Result<(), u64> {
        let dw1 =
            (3 << 1) | (ty << 3) | ((ep.max_burst as u32) << 8) | ((ep.max_packet as u32) << 16);
        self.write_ctx_u32(off, 0, 0)?;
        self.write_ctx_u32(off, 4, dw1)?;
        self.write_ctx_u32(off, 8, (ring_bus as u32) | 1)?;
        self.write_ctx_u32(off, 12, (ring_bus >> 32) as u32)?;
        self.write_ctx_u32(off, 16, ep.max_packet as u32)?;
        Ok(())
    }

    fn ctx_stride(&self) -> usize {
        if self.ctx64 { 64 } else { 32 }
    }

    fn write_ctx_u32(&mut self, base: usize, off: usize, val: u32) -> Result<(), u64> {
        unsafe {
            let p = self.pool_va.add(base + off) as *mut u32;
            p.write_volatile(val);
        }
        Ok(())
    }

    /// Zeroes the ring page at pool offset `ring_off`.
    fn clear_ring(&mut self, ring_off: usize) {
        unsafe {
            core::ptr::write_bytes(self.pool_va.add(ring_off), 0, 0x1000);
        }
    }

    /// TRB slots of the ring at pool offset `ring_off`.
    fn ring_slots<'a>(&self, ring_off: usize) -> &'a mut [Trb] {
        // SAFETY: the pool stays mapped for the life of the process. Each ring page has one user
        // at a time, and the slice does not outlive one push.
        unsafe {
            core::slice::from_raw_parts_mut(self.pool_va.add(ring_off) as *mut Trb, RING_TRBS)
        }
    }

    /// Pushes `trb` onto the ring at pool offset `ring_off`. The ring writes the link TRB at the
    /// last slot and wraps.
    fn push_trb(
        &mut self,
        ring: fn(&mut Self) -> &mut ProducerRing,
        ring_off: usize,
        trb: Trb,
    ) -> Result<(), u64> {
        let bus = self.irq.host.bus_addr(ring_off, 4096)?;
        let slots = self.ring_slots(ring_off);
        ring(self).push(slots, trb, bus);
        Ok(())
    }

    fn enqueue_cmd(&mut self, trb: Trb) -> Result<(), u64> {
        self.push_trb(|x| &mut x.cmd, pool::CMD_RING_OFF, trb)
    }

    fn enqueue_ep0(&mut self, trb: Trb) -> Result<(), u64> {
        self.push_trb(|x| &mut x.dev.ep0, self.dev.ep0_ring_off, trb)
    }

    fn enqueue_ep_out(&mut self, trb: Trb) -> Result<(), u64> {
        self.push_trb(|x| &mut x.ep_out, pool::EP_OUT_RING_OFF, trb)
    }

    fn enqueue_ep_in(&mut self, trb: Trb) -> Result<(), u64> {
        self.push_trb(|x| &mut x.ep_in, pool::EP_IN_RING_OFF, trb)
    }

    fn doorbell(&self, slot: u8, target: u8) -> Result<(), u64> {
        let off = doorbell_offset(self.db_base, slot);
        self.regs.write32(off, target as u32);
        Ok(())
    }

    /// Blocks for the next event of any type and returns it. Port changes are handled first.
    ///
    /// The controller IRQ wakes the call. `deadline_ns` is only a watchdog.
    fn next_event(&mut self, deadline_ns: u64) -> Result<Trb, u64> {
        let Self {
            irq,
            events,
            regs,
            pool_va,
            rt_base,
            op_base,
            evt_bus,
            ..
        } = self;
        let ev = complete_with(
            irq,
            deadline_ns,
            || pop_event(events, *pool_va, regs, *rt_base, *evt_bus),
            || ack_source(regs, *rt_base, *op_base),
        )
        .map_err(watchdog_code)?;
        self.on_event(&ev);
        Ok(ev)
    }

    /// Records port changes and hub reports. Other events belong to the caller.
    fn on_event(&mut self, ev: &Trb) {
        match ev.trb_type() {
            trb_type::PORT_STATUS_CHANGE => self.on_port_change(ev.port_id()),
            trb_type::TRANSFER_EVENT => self.on_hub_status(ev),
            _ => {}
        }
    }

    /// Waits for the Command Completion event. A lost device does not end the wait: the
    /// controller completes every command.
    fn wait_cmd_completion(&mut self) -> Result<Trb, u64> {
        let deadline = now() + WATCHDOG_NS;
        loop {
            let ev = self
                .next_event(deadline)
                .inspect_err(|_| write(b"usbd: xhci cmd completion timeout\n"))?;
            if ev.trb_type() == trb_type::COMMAND_COMPLETION {
                return Ok(ev);
            }
        }
    }

    /// Waits for the Transfer Event of endpoint `ep` of the active device and returns
    /// `(completion code, residual bytes)`. Ends with [`ERR_GONE`] when the device is lost.
    fn wait_transfer_event(&mut self, ep: u8) -> Result<(u32, u32), u64> {
        let deadline = now() + WATCHDOG_NS;
        while !self.dev_gone() {
            let ev = self
                .next_event(deadline)
                .inspect_err(|_| write(b"usbd: xhci transfer timeout\n"))?;
            if ev.trb_type() == trb_type::TRANSFER_EVENT
                && ev.slot_id() == self.dev.slot_id
                && ev.endpoint_id() == ep
            {
                return Ok((ev.completion_code(), ev.residual()));
            }
        }
        Err(ERR_GONE)
    }

    fn wait_transfer_ok(&mut self, ep: u8) -> Result<(), u64> {
        let (cc, _) = self.wait_transfer_event(ep)?;
        if cc == trb_cc::SUCCESS || cc == trb_cc::SHORT_PACKET {
            return Ok(());
        }
        write(
            Line::new(b"usbd: xhci transfer cc=")
                .dec(u64::from(cc))
                .bytes(),
        );
        Err(6)
    }

    /// Consumes every event that is already queued, without blocking.
    fn drain_events(&mut self) {
        while let Some(ev) = self.poll_event() {
            self.on_event(&ev);
        }
    }

    fn poll_event(&mut self) -> Option<Trb> {
        pop_event(
            &mut self.events,
            self.pool_va,
            &self.regs,
            self.rt_base,
            self.evt_bus,
        )
    }
}

impl HostController for Xhci {
    fn port_reset(&mut self, port: PortId) -> Result<(), u64> {
        if port.0 == 0 || port.0 > self.max_ports {
            return Err(3);
        }
        let off = portsc_offset(self.op_base, port.0);
        let psc = self.regs.read32(off);
        if psc & portsc::CCS == 0 {
            write(b"usbd: xhci port no CCS\n");
            return Err(6);
        }
        // Preserve RWS. The change bits stay: a connection change must reach `on_port_change`.
        let v = (psc & portsc::PRESERVE) | portsc::PP | portsc::PR;
        self.regs.write32(off, v);

        let mut ped = false;
        let deadline = now() + WATCHDOG_NS;
        while !self.gone {
            let s = self.regs.read32(off);
            if s & portsc::PR == 0 && s & portsc::PED != 0 {
                ped = true;
                self.on_port_change(port.0);
                break;
            }
            // Reset completion posts a Port Status Change event (PRC).
            if self.next_event(deadline).is_err() {
                break;
            }
        }
        if !ped {
            let s = self.regs.read32(off);
            write(
                Line::new(b"usbd: xhci port reset PED timeout PORTSC=0x")
                    .hex(s, 8)
                    .bytes(),
            );
            return Err(6);
        }
        Ok(())
    }

    fn control(
        &mut self,
        addr: DeviceAddress,
        setup: &SetupPacket,
        data: &mut [u8],
    ) -> Result<Completion, u64> {
        if !self.dev.addressed || addr.0 != self.dev.slot_id {
            return Err(8);
        }
        if self.dev_gone() {
            return Err(ERR_GONE);
        }
        let pkt = setup.encode();
        let len = setup.w_length as usize;
        let dir_in = setup.bm_request_type & 0x80 != 0;
        let has_data = len > 0;
        if has_data && data.len() < len {
            return Err(3);
        }

        let trt = if !has_data {
            0
        } else if dir_in {
            3
        } else {
            2
        };
        self.enqueue_ep0(Trb::setup_stage(pkt, trt, self.dev.ep0.cycle()))?;

        if has_data {
            let xfer_page = self.irq.host.bus_addr(pool::XFER_BUF_OFF, 4096)?;
            let ctrl_bus = xfer_page + xfer_off::CTRL as u64;
            if !dir_in {
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        data.as_ptr(),
                        self.pool_va.add(pool::XFER_BUF_OFF + xfer_off::CTRL),
                        len,
                    );
                }
            } else {
                unsafe {
                    core::ptr::write_bytes(
                        self.pool_va.add(pool::XFER_BUF_OFF + xfer_off::CTRL),
                        0,
                        len,
                    );
                }
            }
            self.enqueue_ep0(Trb::data_stage(
                ctrl_bus,
                len as u32,
                dir_in,
                self.dev.ep0.cycle(),
                false,
            ))?;
        }

        // Status DIR: IN if no data or OUT data; OUT if IN data.
        let status_in = !has_data || !dir_in;
        self.enqueue_ep0(Trb::status_stage(status_in, self.dev.ep0.cycle(), true))?;
        self.doorbell(self.dev.slot_id, CONTROL_DCI)?;
        self.wait_transfer_ok(CONTROL_DCI)?;

        if has_data && dir_in {
            unsafe {
                core::ptr::copy_nonoverlapping(
                    self.pool_va.add(pool::XFER_BUF_OFF + xfer_off::CTRL),
                    data.as_mut_ptr(),
                    len,
                );
            }
        }
        Ok(Completion {
            status: TransferStatus::Ok,
            actual_len: if has_data { len } else { 0 },
        })
    }

    fn bulk_in(&mut self, ep: Endpoint, buf: &mut [u8]) -> Result<Completion, u64> {
        if ep.addr.0 != self.dev.slot_id || !ep.dir_in {
            return Err(8);
        }
        let actual = self.bulk_in_raw(buf).map_err(xfer_error_code)?;
        Ok(Completion {
            status: TransferStatus::Ok,
            actual_len: actual,
        })
    }

    fn bulk_out(&mut self, ep: Endpoint, buf: &[u8]) -> Result<Completion, u64> {
        if ep.addr.0 != self.dev.slot_id || ep.dir_in {
            return Err(8);
        }
        let actual = self.bulk_out_raw(buf).map_err(xfer_error_code)?;
        Ok(Completion {
            status: TransferStatus::Ok,
            actual_len: actual,
        })
    }
}

impl Xhci {
    /// Largest bulk transfer: the pool bounce buffer.
    pub(crate) const MAX_BULK: usize = xfer_off::DATA_LEN;

    /// Sends `data` on the Bulk-Only OUT endpoint through the bounce buffer.
    pub(crate) fn bulk_out_raw(&mut self, data: &[u8]) -> Result<usize, XferError> {
        let msd = self.bulk_ready(data.len())?;
        let bus = self.data_bus()?;
        unsafe {
            core::ptr::copy_nonoverlapping(data.as_ptr(), self.data_va(), data.len());
        }
        self.enqueue_ep_out(Trb::normal(
            bus,
            data.len() as u32,
            self.ep_out.cycle(),
            true,
        ))
        .map_err(|_| XferError::Device)?;
        self.doorbell(self.dev.slot_id, dci(msd.bulk_out.number, false))
            .map_err(|_| XferError::Device)?;
        let residual = self.finish_bulk(dci(msd.bulk_out.number, false), data.len())?;
        Ok(data.len() - residual)
    }

    /// Reads from the Bulk-Only IN endpoint through the bounce buffer.
    pub(crate) fn bulk_in_raw(&mut self, buf: &mut [u8]) -> Result<usize, XferError> {
        let msd = self.bulk_ready(buf.len())?;
        let bus = self.data_bus()?;
        unsafe {
            core::ptr::write_bytes(self.data_va(), 0, buf.len());
        }
        self.enqueue_ep_in(Trb::normal(bus, buf.len() as u32, self.ep_in.cycle(), true))
            .map_err(|_| XferError::Device)?;
        self.doorbell(self.dev.slot_id, dci(msd.bulk_in.number, true))
            .map_err(|_| XferError::Device)?;
        let actual = buf.len() - self.finish_bulk(dci(msd.bulk_in.number, true), buf.len())?;
        unsafe {
            core::ptr::copy_nonoverlapping(self.data_va(), buf.as_mut_ptr(), actual);
        }
        Ok(actual)
    }

    /// Clears a halted bulk endpoint: Reset Endpoint, Set TR Dequeue Pointer, then
    /// `CLEAR_FEATURE(ENDPOINT_HALT)` (BOT §6.7.2, xHCI §4.10.2.4).
    pub(crate) fn clear_halt_ep(&mut self, dir: DataDir) -> Result<(), XferError> {
        let msd = self.msd.ok_or(XferError::Device)?;
        let (ep, dir_in, ring_off, idx, cycle) = match dir {
            DataDir::None => return Ok(()),
            DataDir::In => (
                msd.bulk_in,
                true,
                pool::EP_IN_RING_OFF,
                self.ep_in.index(),
                self.ep_in.cycle(),
            ),
            DataDir::Out => (
                msd.bulk_out,
                false,
                pool::EP_OUT_RING_OFF,
                self.ep_out.index(),
                self.ep_out.cycle(),
            ),
        };
        let index = dci(ep.number, dir_in);
        if self.ep_state(index) == EP_STATE_HALTED {
            self.command_ok(Trb::reset_endpoint(
                self.dev.slot_id,
                index,
                self.cmd.cycle(),
            ))?;
            let ring_bus = self
                .irq
                .host
                .bus_addr(ring_off, 4096)
                .map_err(|_| XferError::Device)?;
            let deq = ring_bus + (idx as u64) * 16;
            self.command_ok(Trb::set_tr_dequeue(
                deq,
                cycle,
                self.dev.slot_id,
                index,
                self.cmd.cycle(),
            ))?;
        }
        let setup = SetupPacket {
            bm_request_type: DIR_HOST_TO_DEVICE | REQ_RECIPIENT_ENDPOINT,
            b_request: REQ_CLEAR_FEATURE,
            w_value: FEATURE_ENDPOINT_HALT,
            w_index: ep.address as u16,
            w_length: 0,
        };
        let mut empty: [u8; 0] = [];
        self.control(DeviceAddress(self.dev.slot_id), &setup, &mut empty)
            .map_err(|_| XferError::Device)?;
        Ok(())
    }

    /// Bulk-Only Mass Storage Reset, then clear halt on both bulk endpoints.
    pub(crate) fn class_reset(&mut self) -> Result<(), XferError> {
        let msd = self.msd.ok_or(XferError::Device)?;
        let setup = SetupPacket {
            bm_request_type: DIR_HOST_TO_DEVICE | REQ_TYPE_CLASS | REQ_RECIPIENT_INTERFACE,
            b_request: REQ_BOT_RESET,
            w_value: 0,
            w_index: msd.interface as u16,
            w_length: 0,
        };
        let mut empty: [u8; 0] = [];
        self.control(DeviceAddress(self.dev.slot_id), &setup, &mut empty)
            .map_err(|_| XferError::Device)?;
        self.clear_halt_ep(DataDir::In)?;
        self.clear_halt_ep(DataDir::Out)
    }

    fn bulk_ready(&self, len: usize) -> Result<MsdInterface, XferError> {
        match self.msd {
            Some(msd) if !self.gone && len != 0 && len <= xfer_off::DATA_LEN => Ok(msd),
            _ => Err(XferError::Device),
        }
    }

    fn data_bus(&self) -> Result<u64, XferError> {
        let page = self
            .irq
            .host
            .bus_addr(pool::XFER_BUF_OFF, 4096)
            .map_err(|_| XferError::Device)?;
        Ok(page + xfer_off::DATA as u64)
    }

    fn data_va(&self) -> *mut u8 {
        unsafe { self.pool_va.add(pool::XFER_BUF_OFF + xfer_off::DATA) }
    }

    /// Waits for the Transfer Event of a bulk TD and returns the residual byte count.
    fn finish_bulk(&mut self, ep: u8, requested: usize) -> Result<usize, XferError> {
        let (cc, residual) = self.wait_transfer_event(ep).map_err(|e| match e {
            ERR_GONE => XferError::Device,
            _ => XferError::Timeout,
        })?;
        match cc {
            trb_cc::SUCCESS | trb_cc::SHORT_PACKET => Ok((residual as usize).min(requested)),
            trb_cc::STALL_ERROR => Err(XferError::Stall),
            _ => {
                write(
                    Line::new(b"usbd: xhci transfer cc=")
                        .dec(u64::from(cc))
                        .bytes(),
                );
                Err(XferError::Device)
            }
        }
    }

    /// Endpoint state (xHCI §6.2.3.2) from the output Device Context.
    fn ep_state(&self, dci: u8) -> u32 {
        let off = self.dev.dev_ctx_off + dci as usize * self.ctx_stride();
        unsafe { (self.pool_va.add(off) as *const u32).read_volatile() & 0x7 }
    }

    /// Runs one command TRB and requires Success.
    fn command_ok(&mut self, trb: Trb) -> Result<(), XferError> {
        self.enqueue_cmd(trb).map_err(|_| XferError::Device)?;
        self.doorbell(0, 0).map_err(|_| XferError::Device)?;
        let ev = self.wait_cmd_completion().map_err(|_| XferError::Timeout)?;
        if ev.completion_code() == trb_cc::SUCCESS {
            Ok(())
        } else {
            write(
                Line::new(b"usbd: xhci command cc=")
                    .dec(u64::from(ev.completion_code()))
                    .bytes(),
            );
            Err(XferError::Device)
        }
    }
}

impl BulkTransport for Xhci {
    fn max_transfer(&self) -> usize {
        Self::MAX_BULK
    }

    fn bulk_out(&mut self, data: &[u8]) -> Result<usize, XferError> {
        self.bulk_out_raw(data)
    }

    fn bulk_in(&mut self, buf: &mut [u8]) -> Result<usize, XferError> {
        self.bulk_in_raw(buf)
    }

    fn clear_halt(&mut self, dir: DataDir) -> Result<(), XferError> {
        self.clear_halt_ep(dir)
    }

    fn reset_recovery(&mut self) -> Result<(), XferError> {
        self.class_reset()
    }

    fn delay_ms(&mut self, ms: u32) {
        retry_delay_ms(ms);
    }
}

impl StorageHost for Xhci {
    fn service(&mut self) {
        let Self {
            irq,
            regs,
            rt_base,
            op_base,
            ..
        } = self;
        // Clear the interrupt source first. An event that arrives later raises it again.
        irq.reap(|| ack_source(regs, *rt_base, *op_base));
        self.drain_events();
        self.service_hub();
        // After `service_hub`, because it can find out that the hub is gone.
        if self.hub_gone && !self.behind_hub() {
            self.drop_gone_hub();
        }
    }

    fn attach(&mut self) -> Option<Storage> {
        loop {
            self.service();
            match self.attach_next()? {
                Ok(true) => return self.storage,
                Ok(false) => {}
                Err(_) => self.detach(),
            }
        }
    }

    fn attached(&self) -> bool {
        self.storage.is_some() && !self.gone
    }

    fn detach(&mut self) {
        // A port can report a change without a new connection, for example after a port error.
        // `service_hub` reads the port next and drops the bit if nothing is connected.
        if self.gone
            && let Some(target) = self.target.filter(|t| t.hub_port != 0)
            && let Some(hub) = self.hub.as_mut()
            && hub.changed >> target.hub_port & 1 != 0
        {
            hub.pending |= 1 << target.hub_port;
        }
        self.storage = None;
        self.msd = None;
        let dev = core::mem::replace(&mut self.dev, Device::NONE);
        self.disable_slot(dev);
        self.target = None;
        self.gone = false;
        self.hub_watch = false;
        if self.hub_gone {
            self.drop_gone_hub();
        }
    }

    fn irq_wakes(&self) -> u32 {
        self.irq.wakes()
    }
}

/// Bit of root `port` in the pending set. The set covers ports 1 to 63.
fn port_bit(port: u8) -> u64 {
    1u64.checked_shl(u32::from(port)).unwrap_or(0)
}

/// Maps a bulk failure to the old `u64` error codes of [`HostController`].
fn xfer_error_code(e: XferError) -> u64 {
    match e {
        XferError::Stall => 5,
        XferError::Timeout | XferError::Device => 6,
    }
}

/// Takes the next event off the ring and moves `ERDP` past it.
fn pop_event(
    events: &mut EventRing,
    pool_va: *mut u8,
    regs: &Regs,
    rt_base: u64,
    evt_bus: u64,
) -> Option<Trb> {
    let ring = unsafe {
        core::slice::from_raw_parts(pool_va.add(pool::EVT_RING_OFF) as *const Trb, RING_TRBS)
    };
    let trb = events.pop(ring)?;
    let erdp = events.erdp(evt_bus);
    regs.write32(rt_base + rt::ERDP, erdp as u32);
    regs.write32(rt_base + rt::ERDP + 4, (erdp >> 32) as u32);
    Some(trb)
}

/// Clears the controller interrupt source so the level line can drop: `IMAN.IP`, then
/// `USBSTS.EINT`.
fn ack_source(regs: &Regs, rt_base: u64, op_base: u64) {
    regs.write32(rt_base + rt::IMAN, IMAN_IE | IMAN_IP);
    regs.write32(op_base + op::USBSTS, usbsts::EINT);
}

fn watchdog_code(e: WaitError) -> u64 {
    if e == WaitError::Watchdog {
        write(b"usbd: xhci watchdog\n");
    }
    u64::from(e)
}

/// Spec wait: xHCI §5.4.1 allows 16 ms for `HCH`, and the reset to clear `HCRST`.
fn halt_and_reset(regs: &Regs, op_base: u64) -> Result<(), u64> {
    let sts = regs.read32(op_base + op::USBSTS);
    if sts & usbsts::HCH == 0 {
        let cmd = regs.read32(op_base + op::USBCMD);
        regs.write32(op_base + op::USBCMD, cmd & !usbcmd::RS);
        for _ in 0..100 {
            if regs.read32(op_base + op::USBSTS) & usbsts::HCH != 0 {
                break;
            }
            // xHCI §5.4.1: HCH clears within 16 ms after Run/Stop is cleared (register wait).
            sleep_until(now() + 1_000_000);
        }
    }
    let cmd = regs.read32(op_base + op::USBCMD);
    regs.write32(op_base + op::USBCMD, cmd | usbcmd::HCRST);
    for _ in 0..200 {
        let c = regs.read32(op_base + op::USBCMD);
        let s = regs.read32(op_base + op::USBSTS);
        if c & usbcmd::HCRST == 0 && s & usbsts::CNR == 0 {
            return Ok(());
        }
        // xHCI §5.4.1: HCRST clears within 1 ms (register wait).
        sleep_until(now() + 1_000_000);
    }
    Err(6)
}

fn write64(regs: &Regs, offset: u64, value: u64) -> Result<(), u64> {
    regs.write32(offset, value as u32);
    regs.write32(offset + 4, (value >> 32) as u32);
    Ok(())
}

/// Prints `usbd: xhci ports usb3=1..4 usb2=5..8`.
fn write_port_ranges(table: &ProtocolTable) {
    let mut line = Line::new(b"usbd: xhci ports");
    for (protocol, label) in [
        (Protocol::Usb3, &b" usb3="[..]),
        (Protocol::Usb2, &b" usb2="[..]),
    ] {
        if let Some(range) = table.ranges().iter().find(|r| r.protocol == protocol) {
            line = line
                .text(label)
                .dec(range.first.into())
                .text(b"..")
                .dec(range.last().into());
        }
    }
    write(line.bytes());
}

/// Initial EP0 max packet size by xHCI port speed ID (xHCI §4.3.5).
fn default_ep0_mps(speed: u32) -> u16 {
    match speed {
        1 | 2 => 8,
        3 => 64,
        _ => 512,
    }
}
