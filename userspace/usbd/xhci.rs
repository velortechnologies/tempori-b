//! qemu-xhci / VL805 operational bring-up + BOT READ(10) via [`UsbHost`].
//!
//! Path: Halt/Reset → rings → Run → Supported Protocol port ranges → port scan → root-port
//! reset/PED → Enable Slot → Address Device. If the root device is a Hub, power and walk every
//! hub port, then Address each connected device with a route string until one has a
//! Bulk-Only interface. Then SET_CONFIGURATION → Configure Endpoint → BOT READ(10) LBA0.
//! Progress is printed as serial banners; success ends with `usbd: registered sda`.
//! Never prints that line unless SECTOR0_MARK matches.
//!
//! Limit: a device that is skipped (no Bulk-Only interface) keeps its slot. `usbd` does not
//! issue Disable Slot yet.

use crate::enumerate::{self, CONFIG_BUF_LEN};
use crate::irq::UsbIrq;
use crate::log::{write_dec, write_hex2, write_hex8, write_msd};
use crate::service::Storage;
use tempori::driver::{Regs, UsbHost};
use tempori::dynamic::sleep_until;
use tempori::process::now;
use tempori::write;
use tempori_usb::descriptor::{self, MsdInterface};
use tempori_usb::hc::{
    Completion, DIR_DEVICE_TO_HOST, DIR_HOST_TO_DEVICE, DeviceAddress, Endpoint, HostController,
    PortId, SetupPacket, TransferStatus,
};
use tempori_usb::hub::{
    CLASS_HUB, DESCRIPTOR_TYPE_HUB, HubDescriptor, HubRequest, PortFeature, PortStatus,
    route_string,
};
use tempori_usb::irq::{WaitError, complete_with};
use tempori_usb::msc::{DataDir, XferError};
use tempori_usb::xhci::ext_caps::{Protocol, ProtocolTable};
use tempori_usb::xhci::ring::{EventRing, ProducerRing};
use tempori_usb::xhci::{
    ErstEntry, RING_TRBS, Trb, cap, context_size_64, crcr, dci, doorbell_offset, ep_type,
    max_ports, max_scratchpads, max_slots, op, pool, portsc, portsc_offset, rt, trb_cc, trb_type,
    usbcmd, usbsts, xecp_offset, xfer_off,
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
/// Endpoint Context state Halted (xHCI §6.2.3.2).
const EP_STATE_HALTED: u32 = 2;
/// Class | Device | Device-to-host for hub GET_DESCRIPTOR / GET_STATUS.
const RT_HUB_IN: u8 = DIR_DEVICE_TO_HOST | 0x20;
/// Class | Other | Host-to-device for hub SET/CLEAR_FEATURE(port).
const RT_HUB_PORT_OUT: u8 = DIR_HOST_TO_DEVICE | 0x20 | 0x03;
/// Class | Other | Device-to-host for hub GET_STATUS(port).
const RT_HUB_PORT_IN: u8 = DIR_DEVICE_TO_HOST | 0x20 | 0x03;

/// EP0 ring and slot fields that identify the active device.
#[derive(Clone, Copy)]
struct SlotState {
    slot_id: u8,
    dev_ctx_off: usize,
    ep0_ring_off: usize,
    ep0: ProducerRing,
    root_port: u8,
    route_string: u32,
    device_speed: u32,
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
    ep0: ProducerRing,
    ep_out: ProducerRing,
    ep_in: ProducerRing,
    slot_id: u8,
    /// Active output Device Context page for [`Self::slot_id`].
    dev_ctx_off: usize,
    /// Active EP0 transfer ring for control on [`Self::slot_id`].
    ep0_ring_off: usize,
    /// Root hub port that owns the MSC (always 1 on QEMU smoke).
    root_port: u8,
    /// xHCI route string for the MSC (0 = root-attached; hub port nibble otherwise).
    route_string: u32,
    /// Slot Context Speed for the MSC.
    device_speed: u32,
    /// Bulk-Only interface parsed from the configuration descriptor.
    msd: Option<MsdInterface>,
    /// Root port ranges from the Supported Protocol capabilities.
    ports: ProtocolTable,
    /// Ports with a device that wait for enumeration.
    pending: [u8; 8],
    pending_len: usize,
    /// Bit `n` set once port `n` was queued.
    seen_ports: u64,
    /// `bDeviceClass` of the device under enumeration (0 until read).
    device_class: u8,
    addressed: bool,
    configured: bool,
}

impl Xhci {
    /// Halt/reset HC, program rings, Run/Stop, then attempt enum + BOT READ(10).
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

        write(b"usbd: xhci caps caplen=0x");
        write_hex8(cap_len as u32);
        write(b" slots=");
        write_dec(slots);
        write(b" ports=");
        write_dec(ports as u32);
        write(b"\n");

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
            // Scratchpad pages collide with DEV_CTX/INPUT/EP rings in the 16-page
            // pool. qemu-xhci reports 0; refuse rather than half-init BOT.
            write(b"usbd: xhci scratchpads block BOT pool layout\n");
            if scratch > 8 {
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
            ep0: ProducerRing::new(RING_TRBS),
            ep_out: ProducerRing::new(RING_TRBS),
            ep_in: ProducerRing::new(RING_TRBS),
            slot_id: 0,
            dev_ctx_off: pool::DEV_CTX_OFF,
            ep0_ring_off: pool::EP0_RING_OFF,
            root_port: 0,
            route_string: 0,
            device_speed: 0,
            msd: None,
            ports: ports_table,
            pending: [0; 8],
            pending_len: 0,
            seen_ports: 0,
            device_class: 0,
            addressed: false,
            configured: false,
        };

        if scratch > 0 {
            write(b"usbd: xhci BOT blocked (scratchpads>0)\n");
            return Ok(xhci);
        }

        if let Err(e) = xhci.enumerate_and_bot() {
            write(b"usbd: xhci enum/BOT stopped err=");
            write_dec(e as u32);
            write(b"\n");
            // Bring-up itself succeeded (Run bit); `storage()` stays `None`.
        }

        Ok(xhci)
    }

    /// Finds an attached Bulk-Only device on a root port or behind a hub and configures it.
    ///
    /// Boot attach comes from the initial port scan. Later changes arrive as Port Status Change
    /// events and join the same pending list.
    fn enumerate_and_bot(&mut self) -> Result<(), u64> {
        self.scan_ports()?;
        while let Some(port) = self.take_pending() {
            match self.attach_and_select(port) {
                Ok(()) => {
                    write(b"usbd: xhci set_config\n");
                    self.configure_msc_endpoints()?;
                    write(b"usbd: xhci eps configured\n");
                    return self.msc_ready();
                }
                Err(e) => {
                    write(b"usbd: xhci port ");
                    write_dec(port as u32);
                    write(b" skipped class=0x");
                    write_hex2(self.device_class);
                    write(b" err=");
                    write_dec(e as u32);
                    write(b"\n");
                }
            }
        }
        write(b"usbd: xhci no Bulk-Only device found\n");
        Err(6)
    }

    /// Powers every root port and collects ports with a device, from `PORTSC` and PSC events.
    ///
    /// This is the first status read of a root hub. The loop is bounded.
    fn scan_ports(&mut self) -> Result<(), u64> {
        let deadline = now() + WATCHDOG_NS;
        loop {
            for port in 1..=self.max_ports {
                if self.ports.protocol_of(port).is_none() {
                    continue;
                }
                let off = portsc_offset(self.op_base, port);
                if self.regs.read32(off) & portsc::PP == 0 {
                    let psc = self.regs.read32(off);
                    self.regs
                        .write32(off, (psc & portsc::PRESERVE) | portsc::PP);
                }
                self.on_port_change(port)?;
            }
            self.drain_events()?;
            if self.pending_len > 0 {
                return Ok(());
            }
            // The next attach arrives as a Port Status Change event.
            if self.next_event(deadline).is_err() {
                break;
            }
        }
        write(b"usbd: xhci port CCS timeout\n");
        for port in 1..=self.max_ports {
            let psc = self.regs.read32(portsc_offset(self.op_base, port));
            write(b"usbd: xhci PORTSC");
            write_dec(port as u32);
            write(b"=0x");
            write_hex8(psc);
            write(b"\n");
        }
        Err(6)
    }

    /// Handles a change on `port`: clears the change bits and queues the port if a device is
    /// connected.
    fn on_port_change(&mut self, port: u8) -> Result<(), u64> {
        if port == 0 || port > self.max_ports {
            return Ok(());
        }
        let psc = self.regs.read32(portsc_offset(self.op_base, port));
        self.clear_port_change(port)?;
        if psc & portsc::CCS != 0 {
            self.queue_port(port);
        }
        Ok(())
    }

    /// Queues `port` once. A port already queued or taken is ignored.
    fn queue_port(&mut self, port: u8) {
        let bit = 1u64.checked_shl(u32::from(port)).unwrap_or(0);
        if bit == 0 || self.seen_ports & bit != 0 || self.pending_len == self.pending.len() {
            return;
        }
        self.seen_ports |= bit;
        self.pending[self.pending_len] = port;
        self.pending_len += 1;
    }

    fn take_pending(&mut self) -> Option<u8> {
        if self.pending_len == 0 {
            return None;
        }
        let port = self.pending[0];
        self.pending.copy_within(1..self.pending_len, 0);
        self.pending_len -= 1;
        Some(port)
    }

    /// Resets or trains the root port, addresses the device and selects its Bulk-Only
    /// configuration. A hub is walked port by port.
    fn attach_and_select(&mut self, port: u8) -> Result<(), u64> {
        self.device_class = 0;
        self.attach_port(port)?;
        write(b"usbd: xhci port PED on=");
        write_dec(port as u32);
        write(b"\n");

        let psc = self.regs.read32(portsc_offset(self.op_base, port));
        let root_speed = portsc::speed(psc);
        if root_speed == 0 {
            write(b"usbd: xhci port speed unknown\n");
            return Err(6);
        }

        self.enable_and_address(
            pool::DEV_CTX_OFF,
            pool::EP0_RING_OFF,
            port,
            0,
            root_speed,
            false,
            0,
        )?;
        write(b"usbd: xhci addressed slot=");
        write_dec(self.slot_id as u32);
        write(b"\n");

        let device = enumerate::read_device(self, DeviceAddress(self.slot_id))?;
        self.device_class = device.class;
        write(b"usbd: xhci root class=0x");
        write_hex8(device.class as u32);
        write(b"\n");

        if device.class == CLASS_HUB {
            write(b"usbd: xhci hub path\n");
            self.select_msd_behind_hub(root_speed)
        } else {
            self.route_string = 0;
            self.device_speed = root_speed;
            self.select_msd()
        }
    }

    /// USB2 port: port reset. USB3 port: wait for link training, reset only if it stays down.
    fn attach_port(&mut self, port: u8) -> Result<(), u64> {
        if self.ports.protocol_of(port) == Some(Protocol::Usb3) {
            let off = portsc_offset(self.op_base, port);
            for _ in 0..100 {
                let psc = self.regs.read32(off);
                if psc & portsc::CCS != 0 && psc & portsc::PED != 0 {
                    self.clear_port_change(port)?;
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
        let len = enumerate::read_config(self, DeviceAddress(self.slot_id), &mut config)?;
        let msd = descriptor::find_msd_bot(&config[..len]).map_err(|_| {
            write(b"usbd: xhci no Bulk-Only interface\n");
            6u64
        })?;
        write_msd(&msd);
        self.set_configuration(msd.config_value as u16)?;
        self.msd = Some(msd);
        Ok(())
    }

    /// Configures the hub, powers every port and tries each connected port in turn.
    fn select_msd_behind_hub(&mut self, hub_speed: u32) -> Result<(), u64> {
        let hub_slot = self.save_slot();
        let mut hub_desc_buf = [0u8; HubDescriptor::FIXED_LEN];
        self.get_hub_descriptor(&mut hub_desc_buf)?;
        let hub_desc = HubDescriptor::decode_fixed(&hub_desc_buf)?;
        write(b"usbd: xhci hub ports=");
        write_dec(hub_desc.b_nbr_ports as u32);
        write(b"\n");

        let mut config = [0u8; CONFIG_BUF_LEN];
        let len = enumerate::read_config(self, DeviceAddress(hub_slot.slot_id), &mut config)?;
        let hub = descriptor::find_hub(&config[..len]).map_err(|_| {
            write(b"usbd: xhci hub config invalid\n");
            6u64
        })?;
        self.set_configuration(hub.config_value as u16)?;
        self.configure_hub_slot(hub_speed, hub_desc.b_nbr_ports)?;

        // The route string holds four bits per tier, so ports above 15 are unreachable.
        let ports = hub_desc.b_nbr_ports.min(MAX_ROUTE_PORT);
        for port in 1..=ports {
            self.hub_set_port_feature(port, PortFeature::Power)?;
        }
        // bPwrOn2PwrGood is in 2 ms units; give QEMU a generous settle.
        let settle_ms = (hub_desc.b_pwr_on_2_pwr_good as u64)
            .saturating_mul(2)
            .max(50);
        for _ in 0..(settle_ms + 9) / 10 {
            // USB 2.0 §11.11: hub bPwrOn2PwrGood settle after port power.
            sleep_until(now() + 10_000_000);
        }

        let mut connected = 0u16;
        for _ in 0..40 {
            for port in 1..=ports {
                if self.hub_get_port_status(port)?.connected() {
                    connected |= 1 << port;
                }
            }
            if connected != 0 {
                break;
            }
            // USB 2.0 §11.11: hub port status needs the hub interrupt endpoint, which `usbd` does not read.
            sleep_until(now() + 5_000_000);
        }
        if connected == 0 {
            write(b"usbd: xhci hub has no connected port\n");
            return Err(6);
        }

        for port in 1..=ports {
            if connected & (1 << port) == 0 {
                continue;
            }
            match self.select_msd_on_hub_port(&hub_slot, port) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    write(b"usbd: xhci hub port ");
                    write_dec(port as u32);
                    write(b" skipped class=0x");
                    write_hex2(self.device_class);
                    write(b" err=");
                    write_dec(e as u32);
                    write(b"\n");
                    self.restore_slot(&hub_slot);
                }
            }
        }
        Err(6)
    }

    /// Resets hub `port`, addresses the device behind it with a route string and selects its
    /// Bulk-Only configuration.
    fn select_msd_on_hub_port(&mut self, hub: &SlotState, port: u8) -> Result<(), u64> {
        self.device_class = 0;
        let mut st = self.hub_get_port_status(port)?;
        if st.connection_changed() {
            self.hub_clear_port_feature(port, PortFeature::CConnection)?;
        }

        self.hub_set_port_feature(port, PortFeature::Reset)?;
        let mut enabled = false;
        for _ in 0..200 {
            st = self.hub_get_port_status(port)?;
            let resetting = st.w_port_status & tempori_usb::hub::port_status::RESET != 0;
            if st.enabled() && !resetting {
                enabled = true;
                break;
            }
            // USB 2.0 §7.1.7.5: TDRSTR, hold hub port reset for at least 50 ms.
            sleep_until(now() + 5_000_000);
        }
        if !enabled {
            write(b"usbd: xhci hub port reset failed\n");
            return Err(6);
        }
        if st.reset_changed() {
            self.hub_clear_port_feature(port, PortFeature::CReset)?;
        }
        let child_speed = st.xhci_speed();
        write(b"usbd: xhci hub port enabled speed=");
        write_dec(child_speed);
        write(b"\n");

        // Keep the hub device context; address the child on the second pool pages.
        self.enable_and_address(
            pool::DEV_CTX2_OFF,
            pool::EP0_RING2_OFF,
            hub.root_port,
            route_string(&[port]).ok_or(3u64)?,
            child_speed,
            false,
            0,
        )?;
        write(b"usbd: xhci msc behind hub slot=");
        write_dec(self.slot_id as u32);
        write(b" route=0x");
        write_hex8(self.route_string);
        write(b"\n");
        let device = enumerate::read_device(self, DeviceAddress(self.slot_id))?;
        self.device_class = device.class;
        self.select_msd()
    }

    fn save_slot(&self) -> SlotState {
        SlotState {
            slot_id: self.slot_id,
            dev_ctx_off: self.dev_ctx_off,
            ep0_ring_off: self.ep0_ring_off,
            ep0: self.ep0,
            root_port: self.root_port,
            route_string: self.route_string,
            device_speed: self.device_speed,
        }
    }

    /// Makes `state` the active slot again, so hub requests reach the hub after a failed child.
    fn restore_slot(&mut self, state: &SlotState) {
        self.slot_id = state.slot_id;
        self.dev_ctx_off = state.dev_ctx_off;
        self.ep0_ring_off = state.ep0_ring_off;
        self.ep0 = state.ep0;
        self.root_port = state.root_port;
        self.route_string = state.route_string;
        self.device_speed = state.device_speed;
        self.msd = None;
    }

    fn enable_and_address(
        &mut self,
        dev_ctx_off: usize,
        ep0_ring_off: usize,
        root_port: u8,
        route_string: u32,
        speed: u32,
        is_hub: bool,
        nbr_ports: u8,
    ) -> Result<(), u64> {
        let _ = (is_hub, nbr_ports); // Hub bit applied in Configure Endpoint.
        // Drain any port-status events from the reset.
        self.drain_events()?;

        self.enqueue_cmd(Trb::enable_slot(self.cmd.cycle()))?;
        self.doorbell(0, 0)?;
        let ev = self.wait_cmd_completion()?;
        if ev.completion_code() != trb_cc::SUCCESS {
            write(b"usbd: xhci Enable Slot cc=");
            write_dec(ev.completion_code());
            write(b"\n");
            return Err(6);
        }
        let slot = ev.slot_id();
        if slot == 0 {
            return Err(6);
        }

        self.slot_id = slot;
        self.dev_ctx_off = dev_ctx_off;
        self.ep0_ring_off = ep0_ring_off;
        self.root_port = root_port;
        self.route_string = route_string;
        self.device_speed = speed;

        self.init_ep_ring(ep0_ring_off)?;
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
            write(b"usbd: xhci Address Device cc=");
            write_dec(ev.completion_code());
            write(b"\n");
            return Err(6);
        }
        self.addressed = true;
        self.sync_ep0_max_packet(speed)
    }

    /// Reads the real EP0 packet size and corrects the slot with Evaluate Context.
    ///
    /// Address Device used the speed default (xHCI §4.3.5). The device descriptor holds the
    /// value that the device actually uses.
    fn sync_ep0_max_packet(&mut self, speed: u32) -> Result<(), u64> {
        let default = default_ep0_mps(speed);
        let actual = enumerate::read_ep0_max_packet(self, DeviceAddress(self.slot_id))?;
        if actual == default {
            return Ok(());
        }
        write(b"usbd: xhci ep0 mps ");
        write_dec(default as u32);
        write(b" -> ");
        write_dec(actual as u32);
        write(b"\n");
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
            self.slot_id,
            self.cmd.cycle(),
        ))?;
        self.doorbell(0, 0)?;
        let ev = self.wait_cmd_completion()?;
        if ev.completion_code() != trb_cc::SUCCESS {
            // Keep the speed default. QEMU accepts it; a real device with another size would not.
            write(b"usbd: xhci Evaluate Context cc=");
            write_dec(ev.completion_code());
            write(b" (keeping default ep0 mps)\n");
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

    fn configure_hub_slot(&mut self, speed: u32, nbr_ports: u8) -> Result<(), u64> {
        let cs = self.ctx_stride();
        unsafe {
            core::ptr::write_bytes(self.pool_va.add(pool::INPUT_CTX_OFF), 0, 0x1000);
        }
        // Add Slot only — set Hub + Number of Ports; leave EP0 dequeue alone.
        self.write_ctx_u32(pool::INPUT_CTX_OFF, 0, 0)?;
        self.write_ctx_u32(pool::INPUT_CTX_OFF, 4, 1 << 0)?;

        let slot_off = pool::INPUT_CTX_OFF + cs;
        // Hub=1 (bit 26), Context Entries=1, Speed, Route=0.
        let dw0 = (1u32 << 27) | (1u32 << 26) | ((speed & 0xf) << 20);
        let dw1 = ((self.root_port as u32) << 16) | ((nbr_ports as u32) << 24);
        self.write_ctx_u32(slot_off, 0, dw0)?;
        self.write_ctx_u32(slot_off, 4, dw1)?;

        let input_bus = self.irq.host.bus_addr(pool::INPUT_CTX_OFF, 4096)?;
        self.enqueue_cmd(Trb::configure_endpoint(
            input_bus,
            self.slot_id,
            self.cmd.cycle(),
        ))?;
        self.doorbell(0, 0)?;
        let ev = self.wait_cmd_completion()?;
        if ev.completion_code() != trb_cc::SUCCESS {
            write(b"usbd: xhci Configure Hub cc=");
            write_dec(ev.completion_code());
            write(b"\n");
            return Err(6);
        }
        write(b"usbd: xhci hub configured\n");
        Ok(())
    }

    fn configure_msc_endpoints(&mut self) -> Result<(), u64> {
        if !self.addressed {
            return Err(8);
        }
        let msd = self.msd.ok_or(8u64)?;
        self.init_ep_ring(pool::EP_OUT_RING_OFF)?;
        self.init_ep_ring(pool::EP_IN_RING_OFF)?;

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
        let speed = self.device_speed;
        let dw0 = (self.route_string & 0xf_ffff) | (entries << 27) | ((speed & 0xf) << 20);
        let dw1 = (self.root_port as u32) << 16;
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
            self.slot_id,
            self.cmd.cycle(),
        ))?;
        self.doorbell(0, 0)?;
        let ev = self.wait_cmd_completion()?;
        if ev.completion_code() != trb_cc::SUCCESS {
            write(b"usbd: xhci Configure Endpoint cc=");
            write_dec(ev.completion_code());
            write(b"\n");
            return Err(6);
        }
        self.configured = true;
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
        self.control(DeviceAddress(self.slot_id), &setup, buf)?;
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
        self.control(DeviceAddress(self.slot_id), &setup, &mut empty)?;
        Ok(())
    }

    fn hub_set_port_feature(&mut self, port: u8, feature: PortFeature) -> Result<(), u64> {
        let setup = SetupPacket {
            bm_request_type: RT_HUB_PORT_OUT,
            b_request: HubRequest::SetFeature as u8,
            w_value: feature as u16,
            w_index: port as u16,
            w_length: 0,
        };
        let mut empty: [u8; 0] = [];
        self.control(DeviceAddress(self.slot_id), &setup, &mut empty)?;
        Ok(())
    }

    fn hub_clear_port_feature(&mut self, port: u8, feature: PortFeature) -> Result<(), u64> {
        let setup = SetupPacket {
            bm_request_type: RT_HUB_PORT_OUT,
            b_request: HubRequest::ClearFeature as u8,
            w_value: feature as u16,
            w_index: port as u16,
            w_length: 0,
        };
        let mut empty: [u8; 0] = [];
        self.control(DeviceAddress(self.slot_id), &setup, &mut empty)?;
        Ok(())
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
        self.control(DeviceAddress(self.slot_id), &setup, &mut buf)?;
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

    fn msc_ready(&self) -> Result<(), u64> {
        if !self.configured {
            return Err(8);
        }
        Ok(())
    }

    /// Where the configured Bulk-Only interface sits, or `None` without storage.
    pub fn storage(&self) -> Option<Storage> {
        self.configured.then_some(Storage {
            backend: 1,
            speed: self.device_speed as u8,
            port: self.root_port,
            hub_port: (self.route_string & 0xf) as u8,
        })
    }

    /// Consumes a pending controller IRQ and prints the IRQ delivery count.
    pub fn report_irq(&mut self) {
        let Self {
            irq,
            regs,
            rt_base,
            op_base,
            ..
        } = self;
        irq.reap(|| ack_source(regs, *rt_base, *op_base));
        write(b"usbd: irq wakes=");
        write_dec(self.irq.wakes());
        write(b"\n");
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

    fn init_ep_ring(&mut self, ring_off: usize) -> Result<(), u64> {
        unsafe {
            core::ptr::write_bytes(self.pool_va.add(ring_off), 0, 0x1000);
        }
        if ring_off == pool::EP0_RING_OFF || ring_off == pool::EP0_RING2_OFF {
            self.ep0 = ProducerRing::new(RING_TRBS);
        } else if ring_off == pool::EP_OUT_RING_OFF {
            self.ep_out = ProducerRing::new(RING_TRBS);
        } else if ring_off == pool::EP_IN_RING_OFF {
            self.ep_in = ProducerRing::new(RING_TRBS);
        }
        Ok(())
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
        let slots = unsafe {
            core::slice::from_raw_parts_mut(self.pool_va.add(ring_off) as *mut Trb, RING_TRBS)
        };
        ring(self).push(slots, trb, bus);
        Ok(())
    }

    fn enqueue_cmd(&mut self, trb: Trb) -> Result<(), u64> {
        self.push_trb(|x| &mut x.cmd, pool::CMD_RING_OFF, trb)
    }

    fn enqueue_ep0(&mut self, trb: Trb) -> Result<(), u64> {
        self.push_trb(|x| &mut x.ep0, self.ep0_ring_off, trb)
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
        if ev.trb_type() == trb_type::PORT_STATUS_CHANGE {
            self.on_port_change(ev.port_id())?;
        }
        Ok(ev)
    }

    /// Blocks until an event of type `want` arrives. Other events are consumed.
    fn wait_event(&mut self, want: u32) -> Result<Trb, u64> {
        let deadline = now() + WATCHDOG_NS;
        loop {
            let ev = self.next_event(deadline)?;
            if ev.trb_type() == want {
                return Ok(ev);
            }
        }
    }

    fn wait_cmd_completion(&mut self) -> Result<Trb, u64> {
        self.wait_event(trb_type::COMMAND_COMPLETION)
            .inspect_err(|_| {
                write(b"usbd: xhci cmd completion timeout\n");
            })
    }

    /// Waits for the next Transfer Event and returns `(completion code, residual bytes)`.
    fn wait_transfer_event(&mut self) -> Result<(u32, u32), u64> {
        self.wait_event(trb_type::TRANSFER_EVENT)
            .map(|ev| (ev.completion_code(), ev.residual()))
            .inspect_err(|_| write(b"usbd: xhci transfer timeout\n"))
    }

    fn wait_transfer_ok(&mut self) -> Result<(), u64> {
        let (cc, _) = self.wait_transfer_event()?;
        if cc == trb_cc::SUCCESS || cc == trb_cc::SHORT_PACKET {
            return Ok(());
        }
        write(b"usbd: xhci transfer cc=");
        write_dec(cc);
        write(b"\n");
        Err(6)
    }

    /// Consumes every event that is already queued, without blocking.
    fn drain_events(&mut self) -> Result<(), u64> {
        while let Some(ev) = self.poll_event()? {
            if ev.trb_type() == trb_type::PORT_STATUS_CHANGE {
                self.on_port_change(ev.port_id())?;
            }
        }
        Ok(())
    }

    fn poll_event(&mut self) -> Result<Option<Trb>, u64> {
        Ok(pop_event(
            &mut self.events,
            self.pool_va,
            &self.regs,
            self.rt_base,
            self.evt_bus,
        ))
    }

    fn clear_port_change(&self, port: u8) -> Result<(), u64> {
        let off = portsc_offset(self.op_base, port);
        let psc = self.regs.read32(off);
        let clear = psc
            & (portsc::CSC
                | portsc::PEC
                | portsc::WRC
                | portsc::OCC
                | portsc::PRC
                | portsc::PLC
                | portsc::CEC);
        if clear != 0 {
            let neutral = (psc & portsc::PRESERVE) | clear;
            self.regs.write32(off, neutral);
        }
        Ok(())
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
        // Power on if needed, then assert PR (preserve RWS, clear RW1C).
        let mut v = (psc & portsc::PRESERVE) | portsc::PP | portsc::PR;
        v |= portsc::CSC
            | portsc::PEC
            | portsc::WRC
            | portsc::OCC
            | portsc::PRC
            | portsc::PLC
            | portsc::CEC;
        self.regs.write32(off, v);

        let mut ped = false;
        let deadline = now() + WATCHDOG_NS;
        loop {
            let s = self.regs.read32(off);
            if s & portsc::PR == 0 && s & portsc::PED != 0 {
                ped = true;
                // Clear PRC / CSC.
                let clear = s
                    & (portsc::CSC
                        | portsc::PEC
                        | portsc::WRC
                        | portsc::OCC
                        | portsc::PRC
                        | portsc::PLC
                        | portsc::CEC);
                self.regs
                    .write32(off, (s & portsc::PRESERVE) | clear | portsc::PP);
                break;
            }
            // Reset completion posts a Port Status Change event (PRC).
            if self.next_event(deadline).is_err() {
                break;
            }
        }
        if !ped {
            write(b"usbd: xhci port reset PED timeout PORTSC=0x");
            let s = self.regs.read32(off);
            write_hex8(s);
            write(b"\n");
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
        if !self.addressed || addr.0 != self.slot_id {
            return Err(8);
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
        self.enqueue_ep0(Trb::setup_stage(pkt, trt, self.ep0.cycle()))?;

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
                self.ep0.cycle(),
                false,
            ))?;
        }

        // Status DIR: IN if no data or OUT data; OUT if IN data.
        let status_in = !has_data || !dir_in;
        self.enqueue_ep0(Trb::status_stage(status_in, self.ep0.cycle(), true))?;
        self.doorbell(self.slot_id, 1)?;
        self.wait_transfer_ok()?;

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
        if ep.addr.0 != self.slot_id || !ep.dir_in {
            return Err(8);
        }
        let actual = self.bulk_in_raw(buf).map_err(xfer_error_code)?;
        Ok(Completion {
            status: TransferStatus::Ok,
            actual_len: actual,
        })
    }

    fn bulk_out(&mut self, ep: Endpoint, buf: &[u8]) -> Result<Completion, u64> {
        if ep.addr.0 != self.slot_id || ep.dir_in {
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
        self.doorbell(self.slot_id, dci(msd.bulk_out.number, false))
            .map_err(|_| XferError::Device)?;
        let residual = self.finish_bulk(data.len())?;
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
        self.doorbell(self.slot_id, dci(msd.bulk_in.number, true))
            .map_err(|_| XferError::Device)?;
        let actual = buf.len() - self.finish_bulk(buf.len())?;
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
            self.command_ok(Trb::reset_endpoint(self.slot_id, index, self.cmd.cycle()))?;
            let ring_bus = self
                .irq
                .host
                .bus_addr(ring_off, 4096)
                .map_err(|_| XferError::Device)?;
            let deq = ring_bus + (idx as u64) * 16;
            self.command_ok(Trb::set_tr_dequeue(
                deq,
                cycle,
                self.slot_id,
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
        self.control(DeviceAddress(self.slot_id), &setup, &mut empty)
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
        self.control(DeviceAddress(self.slot_id), &setup, &mut empty)
            .map_err(|_| XferError::Device)?;
        self.clear_halt_ep(DataDir::In)?;
        self.clear_halt_ep(DataDir::Out)
    }

    fn bulk_ready(&self, len: usize) -> Result<MsdInterface, XferError> {
        match self.msd {
            Some(msd) if self.configured && len != 0 && len <= xfer_off::DATA_LEN => Ok(msd),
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
    fn finish_bulk(&mut self, requested: usize) -> Result<usize, XferError> {
        let (cc, residual) = self.wait_transfer_event().map_err(|_| XferError::Timeout)?;
        match cc {
            trb_cc::SUCCESS | trb_cc::SHORT_PACKET => Ok((residual as usize).min(requested)),
            trb_cc::STALL_ERROR => Err(XferError::Stall),
            _ => {
                write(b"usbd: xhci transfer cc=");
                write_dec(cc);
                write(b"\n");
                Err(XferError::Device)
            }
        }
    }

    /// Endpoint state (xHCI §6.2.3.2) from the output Device Context.
    fn ep_state(&self, dci: u8) -> u32 {
        let off = self.dev_ctx_off + dci as usize * self.ctx_stride();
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
            write(b"usbd: xhci command cc=");
            write_dec(ev.completion_code());
            write(b"\n");
            Err(XferError::Device)
        }
    }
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
    write(b"usbd: xhci ports");
    for (protocol, label) in [
        (Protocol::Usb3, &b" usb3="[..]),
        (Protocol::Usb2, &b" usb2="[..]),
    ] {
        if let Some(range) = table.ranges().iter().find(|r| r.protocol == protocol) {
            write(label);
            write_dec(range.first as u32);
            write(b"..");
            write_dec(range.last() as u32);
        }
    }
    write(b"\n");
}

/// Initial EP0 max packet size by xHCI port speed ID (xHCI §4.3.5).
fn default_ep0_mps(speed: u32) -> u16 {
    match speed {
        1 | 2 => 8,
        3 => 64,
        _ => 512,
    }
}
