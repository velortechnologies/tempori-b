//! DWC2 (Synopsys DesignWare USB 2.0 OTG) host backend for BCM283x /
//! QEMU `raspi3ap`.
//!
//! Buffer-DMA host channels via mapped [`Regs`] MMIO. Completions are
//! **IRQ-driven** (`HCINT.CHH` raises the core IRQ). HCDMA takes the bus address the kernel
//! computes from the DTB `dma-ranges` ([`UsbHost::bus_addr`]).
//! Bring-up ends once the Bulk-Only interface is configured; `service` probes the disk.

use crate::enumerate::{self, CONFIG_BUF_LEN};
use crate::irq::UsbIrq;
use crate::log::{write_dec, write_hex8, write_msd};
use crate::service::Storage;
use tempori::driver::{Regs, UsbHost};
use tempori::dynamic::sleep_until;
use tempori::process::now;
use tempori::write;
use tempori_usb::descriptor::{self, MsdInterface};
use tempori_usb::hc::{
    Completion, DIR_DEVICE_TO_HOST, DIR_HOST_TO_DEVICE, DataToggle, DeviceAddress, Endpoint,
    HostController, PortId, SetupPacket, TransferStatus,
};
use tempori_usb::irq::complete_after_irq;
use tempori_usb::msc::{DataDir, XferError};

/// BCM2835/2836/2837 (and Zero 2 W / QEMU raspi3*) USB DWC2 register base.

// Core
const GAHBCFG: u64 = 0x008;
const GUSBCFG: u64 = 0x00c;
const GRSTCTL: u64 = 0x010;
/// Longest wait for a channel halt. The IRQ wakes the wait earlier. This is a watchdog only.
const WATCHDOG_NS: u64 = 2_000_000_000;
const GINTSTS: u64 = 0x014;
const GINTMSK: u64 = 0x018;
const GSNPSID: u64 = 0x040;
const GHWCFG2: u64 = 0x048;

// Host
const HCFG: u64 = 0x400;
const HAINTMSK: u64 = 0x418;
const HPRT0: u64 = 0x440;

// Host channel n base = 0x500 + n * 0x20
const HC_STRIDE: u64 = 0x20;
const HCCHAR: u64 = 0x00;
const HCINT: u64 = 0x08;
const HCINTMSK: u64 = 0x0c;
const HCTSIZ: u64 = 0x10;
const HCDMA: u64 = 0x14;

const GAHBCFG_GLBL_INTR_EN: u32 = 1;
const GAHBCFG_DMA_EN: u32 = 1 << 5;
const GAHBCFG_HBSTLEN_INCR4: u32 = 0x3 << 1;

const GUSBCFG_FORCEHOST: u32 = 1 << 29;
const GRSTCTL_CSFTRST: u32 = 1 << 0;
const GRSTCTL_AHBIDLE: u32 = 1 << 31;

const GINTMSK_HCHINT: u32 = 1 << 25;
const GINTMSK_PRTINT: u32 = 1 << 24;

const HPRT0_CONNSTS: u32 = 1 << 0;
const HPRT0_CONNDET: u32 = 1 << 1;
const HPRT0_ENA: u32 = 1 << 2;
const HPRT0_ENCHNG: u32 = 1 << 3;
const HPRT0_OVRCURRCHNG: u32 = 1 << 5;
const HPRT0_RST: u32 = 1 << 8;
const HPRT0_PWR: u32 = 1 << 12;
const HPRT0_W1C: u32 = HPRT0_CONNDET | HPRT0_ENCHNG | HPRT0_OVRCURRCHNG;

const HCCHAR_EPDIR_IN: u32 = 1 << 15;
const HCCHAR_EPTYPE_CTRL: u32 = 0 << 18;
const HCCHAR_EPTYPE_BULK: u32 = 2 << 18;
const HCCHAR_MC_1: u32 = 1 << 20;
const HCCHAR_CHDIS: u32 = 1 << 30;
const HCCHAR_CHENA: u32 = 1 << 31;

const HCINT_XFRC: u32 = 1 << 0;
const HCINT_CHH: u32 = 1 << 1;
const HCINT_STALL: u32 = 1 << 3;
const HCINT_NAK: u32 = 1 << 4;
const HCINT_XACTERR: u32 = 1 << 7;
const HCINT_BBLERR: u32 = 1 << 8;
const HCINT_ALL: u32 = 0x3fff;

const PID_DATA0: u32 = 0;
const PID_DATA1: u32 = 2;
const PID_SETUP: u32 = 3;

const CH_CTRL: u8 = 0;
const CH_BULK: u8 = 1;

/// `Err` code of a channel that never halted; other codes: 5 STALL, 6 transaction error, 7 NAK.
const ERR_TIMEOUT: u64 = 9;
const ERR_STALL: u64 = 5;
const REQ_CLEAR_FEATURE: u8 = 1;
const REQ_BOT_RESET: u8 = 0xff;
const REQ_TYPE_CLASS: u8 = 0x20;
const REQ_RECIPIENT_INTERFACE: u8 = 0x01;
const REQ_RECIPIENT_ENDPOINT: u8 = 0x02;
const FEATURE_ENDPOINT_HALT: u16 = 0;

/// Full-speed EP0 packet size, valid for the first 8-byte GET_DESCRIPTOR at address 0.
const EP0_MPS_INITIAL: u16 = 8;
const REQ_SET_ADDRESS: u8 = 5;
const REQ_SET_CONFIGURATION: u8 = 9;

/// DMA scratch inside the USB pool (page 0).
mod pool {
    pub const SETUP_OFF: usize = 0x00;
    pub const DATA_OFF: usize = 0x40;
    pub const SECTOR_OFF: usize = 0x400;
    pub const PAGE_LEN: usize = 0x1000;
    /// Bulk data bounce size: `SECTOR_OFF` to the end of the page.
    pub const DATA_LEN: usize = PAGE_LEN - SECTOR_OFF;
}

/// What one channel transfer moved.
struct Moved {
    len: usize,
    packets: u32,
}

/// DWC2 host controller with mapped MMIO + pool DMA buffers.
pub struct Dwc2 {
    irq: UsbIrq,
    regs: Regs,
    pool_va: *mut u8,
    /// Address assigned to the MSC (0 until SET_ADDRESS).
    dev_addr: u8,
    ep0_mps: u16,
    /// Next data toggle of the bulk endpoints.
    bulk_out_toggle: DataToggle,
    bulk_in_toggle: DataToggle,
    configured: bool,
    /// Bulk-Only interface parsed from the configuration descriptor.
    msd: Option<MsdInterface>,
}

impl Dwc2 {
    /// Core + port bring-up, hard-coded QEMU MSD enum, BOT READ(10) LBA0.
    pub fn bring_up(host: UsbHost, regs: Regs, pool_va: *mut u8) -> Result<Self, u64> {
        let snps = regs.read32(GSNPSID);
        write(b"usbd: dwc2 GSNPSID=0x");
        write_hex8(snps);
        write(b"\n");

        let mut hc = Self {
            irq: UsbIrq::new(host),
            regs,
            pool_va,
            dev_addr: 0,
            ep0_mps: EP0_MPS_INITIAL,
            bulk_out_toggle: DataToggle::Data0,
            bulk_in_toggle: DataToggle::Data0,
            configured: false,
            msd: None,
        };

        hc.core_init()?;
        write(b"usbd: dwc2 core init\n");

        hc.port_reset(PortId(1))?;
        write(b"usbd: dwc2 port enabled\n");

        hc.ep0_mps = enumerate::read_ep0_max_packet(&mut hc, DeviceAddress(0))?;
        hc.set_address(1)?;
        write(b"usbd: dwc2 addressed\n");

        let device = enumerate::read_device(&mut hc, DeviceAddress(1))?;
        let mut config = [0u8; CONFIG_BUF_LEN];
        let len = enumerate::read_config(&mut hc, DeviceAddress(1), &mut config)?;
        let msd = descriptor::find_msd_bot(&config[..len]).map_err(|_| {
            write(b"usbd: dwc2 no Bulk-Only interface class=0x");
            write_hex8(device.class as u32);
            write(b"\n");
            6u64
        })?;
        write_msd(&msd);
        hc.set_configuration(msd.config_value as u16)?;
        hc.msd = Some(msd);
        hc.configured = true;
        hc.bulk_out_toggle = DataToggle::Data0;
        hc.bulk_in_toggle = DataToggle::Data0;
        write(b"usbd: dwc2 configured\n");

        Ok(hc)
    }

    /// Where the configured Bulk-Only interface sits, or `None` without storage.
    pub fn storage(&self) -> Option<Storage> {
        self.configured.then_some(Storage {
            backend: 2,
            speed: 0,
            port: 1,
            hub_port: 0,
        })
    }

    /// Prints the IRQ delivery count.
    pub fn report_irq(&mut self) {
        write(b"usbd: irq wakes=");
        write_dec(self.irq.wakes());
        write(b"\n");
    }

    fn core_init(&mut self) -> Result<(), u64> {
        // Soft-reset when AHB is idle (QEMU accepts; real silicon needs it).
        let mut grst = self.rd(GRSTCTL)?;
        if grst & GRSTCTL_AHBIDLE != 0 {
            self.wr(GRSTCTL, grst | GRSTCTL_CSFTRST)?;
            for _ in 0..200 {
                grst = self.rd(GRSTCTL)?;
                if grst & GRSTCTL_CSFTRST == 0 {
                    break;
                }
                // DWC2 databook: poll `GRSTCTL.CSFTRST` until the core clears it (register wait, no IRQ).
                sleep_until(now() + 1_000_000);
            }
            // DWC2 databook: wait for the PHY clock after core soft reset.
            sleep_until(now() + 1_000_000);
        }

        let mut usbcfg = self.rd(GUSBCFG)?;
        usbcfg |= GUSBCFG_FORCEHOST;
        self.wr(GUSBCFG, usbcfg)?;

        // HCFG: 30/60 MHz PHY clock select (HS); QEMU ignores much of this.
        let hcfg = self.rd(HCFG)?;
        self.wr(HCFG, hcfg & !0x3)?;

        let mut ahb = self.rd(GAHBCFG)?;
        ahb |= GAHBCFG_GLBL_INTR_EN | GAHBCFG_DMA_EN | GAHBCFG_HBSTLEN_INCR4;
        self.wr(GAHBCFG, ahb)?;

        self.wr(GINTMSK, GINTMSK_HCHINT | GINTMSK_PRTINT)?;
        self.wr(HAINTMSK, (1 << CH_CTRL) | (1 << CH_BULK))?;
        // Clear sticky global ints.
        let gst = self.rd(GINTSTS)?;
        let _ = self.wr(GINTSTS, gst);

        let _ = self.rd(GHWCFG2)?;
        Ok(())
    }

    fn set_address(&mut self, addr: u8) -> Result<(), u64> {
        let setup = SetupPacket {
            bm_request_type: DIR_HOST_TO_DEVICE,
            b_request: REQ_SET_ADDRESS,
            w_value: addr as u16,
            w_index: 0,
            w_length: 0,
        };
        let mut empty: [u8; 0] = [];
        self.control(DeviceAddress(0), &setup, &mut empty)?;
        self.dev_addr = addr;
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
        self.control(DeviceAddress(self.dev_addr), &setup, &mut empty)?;
        Ok(())
    }

    /// One host-channel transfer (DMA). `buf_off` is pool offset; length bytes.
    fn channel_xfer(
        &mut self,
        ch: u8,
        ep: Endpoint,
        mps: u16,
        eptype: u32,
        dir_in: bool,
        pid: u32,
        buf_off: usize,
        len: usize,
    ) -> Result<Moved, u64> {
        if mps == 0 {
            return Err(3);
        }
        let pktcnt = if len == 0 {
            1u32
        } else {
            ((len as u32) + (mps as u32) - 1) / (mps as u32)
        };
        let base = hc_base(ch);
        let bus = self.dma_bus(buf_off)?;

        // Program HCCHAR without CHENA first.
        let mut hcchar = (mps as u32)
            | ((ep.number as u32) << 11)
            | eptype
            | HCCHAR_MC_1
            | ((ep.addr.0 as u32) << 22);
        if dir_in {
            hcchar |= HCCHAR_EPDIR_IN;
        }
        self.wr(base + HCCHAR, hcchar)?;

        self.wr(base + HCINT, HCINT_ALL)?;
        // Every halt cause ends in CHH in DMA mode, so CHH alone raises the IRQ.
        self.wr(base + HCINTMSK, HCINT_CHH)?;
        self.wr(base + HCTSIZ, (len as u32) | (pktcnt << 19) | (pid << 29))?;
        self.wr(base + HCDMA, bus)?;

        // Arm channel.
        self.wr(base + HCCHAR, hcchar | HCCHAR_CHENA)?;

        let hcint = self.wait_ch_halt(ch)?;
        let hctsiz = self.rd(base + HCTSIZ)?;
        let remain = hctsiz & 0x7_ffff;
        let actual = if len == 0 {
            0
        } else {
            len.saturating_sub(remain as usize)
        };

        if hcint & HCINT_XFRC != 0 {
            // The core counts HCTSIZ.PKTCNT down once per packet.
            let left = hctsiz >> 19 & 0x3ff;
            return Ok(Moved {
                len: actual,
                packets: pktcnt.saturating_sub(left),
            });
        }
        if hcint & HCINT_STALL != 0 {
            write(b"usbd: dwc2 STALL ch=");
            write_dec(ch as u32);
            write(b"\n");
            return Err(ERR_STALL);
        }
        if hcint & (HCINT_XACTERR | HCINT_BBLERR) != 0 {
            write(b"usbd: dwc2 xact/babble hcint=0x");
            write_hex8(hcint);
            write(b"\n");
            return Err(6);
        }
        // NAK on bulk/control: core may auto-retry; if we halted with only NAK,
        // treat as retryable failure.
        if hcint & HCINT_NAK != 0 && hcint & HCINT_XFRC == 0 {
            write(b"usbd: dwc2 NAK hcint=0x");
            write_hex8(hcint);
            write(b"\n");
            return Err(7);
        }
        write(b"usbd: dwc2 ch halt hcint=0x");
        write_hex8(hcint);
        write(b"\n");
        Err(6)
    }

    /// Waits for the channel halt interrupt (`HCINT.CHH`). The controller IRQ wakes the wait.
    fn wait_ch_halt(&mut self, ch: u8) -> Result<u32, u64> {
        let base = hc_base(ch);
        let Self { irq, regs, .. } = self;
        let deadline = now() + WATCHDOG_NS;
        let done = complete_after_irq(
            irq,
            deadline,
            || {
                let hcint = regs.read32(base + HCINT);
                (hcint & HCINT_CHH != 0).then_some(hcint)
            },
            || {
                // Port changes also raise the core IRQ. Clear them so the level line can drop.
                let hprt = regs.read32(HPRT0);
                // ENA is write-1-to-disable: keep it clear. The change bits clear on write 1.
                regs.write32(HPRT0, hprt & !HPRT0_ENA);
            },
        );
        let hcint = match done {
            Ok(hcint) => hcint,
            Err(e) => {
                write(b"usbd: dwc2 ch timeout\n");
                // Best-effort halt.
                let hcchar = self.rd(base + HCCHAR).unwrap_or(0);
                let _ = self.wr(base + HCCHAR, hcchar | HCCHAR_CHDIS | HCCHAR_CHENA);
                return Err(u64::from(e));
            }
        };
        self.wr(base + HCINT, HCINT_ALL)?;
        // Ensure channel disabled.
        let hcchar = self.rd(base + HCCHAR)?;
        if hcchar & HCCHAR_CHENA != 0 {
            self.wr(base + HCCHAR, (hcchar | HCCHAR_CHDIS) & !HCCHAR_CHENA)?;
        }
        Ok(hcint)
    }

    fn dma_bus(&self, off: usize) -> Result<u32, u64> {
        // `UsbHost::bus_addr` requires a page-aligned pool offset; fold the
        // within-page byte offset into the returned PA.
        let page = off & !0xfff;
        let within = (off & 0xfff) as u64;
        let bus = self.irq.host.bus_addr(page, 4096)? + within;
        // HCDMA is 32 bits wide.
        u32::try_from(bus).map_err(|_| 5)
    }

    fn rd(&self, off: u64) -> Result<u32, u64> {
        Ok(self.regs.read32(off))
    }

    fn wr(&self, off: u64, val: u32) -> Result<(), u64> {
        self.regs.write32(off, val);
        Ok(())
    }

    /// Read-modify HPRT0 without accidentally W1C-clearing change bits.
    fn hprt_rmw(&self, clear: u32, set: u32) -> Result<(), u64> {
        let mut h = self.rd(HPRT0)?;
        h &= !HPRT0_W1C;
        h &= !clear;
        h |= set;
        self.wr(HPRT0, h)
    }
}

impl HostController for Dwc2 {
    fn port_reset(&mut self, _port: PortId) -> Result<(), u64> {
        // Power on.
        self.hprt_rmw(0, HPRT0_PWR)?;
        // USB 2.0 §7.2.4.1: wait for VBUS power-up before reset.
        sleep_until(now() + 10_000_000);

        // Clear connect-detect if latched, then assert reset ≥50 ms.
        let h = self.rd(HPRT0)?;
        if h & HPRT0_CONNDET != 0 {
            self.wr(HPRT0, (h & !HPRT0_W1C) | HPRT0_CONNDET)?;
        }
        self.hprt_rmw(0, HPRT0_RST)?;
        // USB 2.0 §7.1.7.5: TDRSTR, hold port reset for at least 50 ms.
        sleep_until(now() + 60_000_000);
        self.hprt_rmw(HPRT0_RST, 0)?;
        // USB 2.0 §7.1.7.5: TRSTRCY, 10 ms reset recovery.
        sleep_until(now() + 10_000_000);

        // Pulse W1C enable-change / connect-det so QEMU re-latches PED
        // (eggman / raspi3 bare-metal sequence).
        self.wr(HPRT0, HPRT0_PWR | HPRT0_ENCHNG | HPRT0_CONNDET)?;
        // QEMU latches PED after the enable-change pulse; the port change IRQ is not modeled.
        sleep_until(now() + 5_000_000);

        let mut enabled = false;
        for _ in 0..100 {
            let hprt = self.rd(HPRT0)?;
            if hprt & HPRT0_ENCHNG != 0 {
                self.wr(HPRT0, (hprt & !HPRT0_W1C) | HPRT0_ENCHNG)?;
            }
            if hprt & HPRT0_CONNDET != 0 {
                self.wr(HPRT0, (hprt & !HPRT0_W1C) | HPRT0_CONNDET)?;
            }
            if hprt & HPRT0_ENA != 0 && hprt & HPRT0_CONNSTS != 0 {
                enabled = true;
                break;
            }
            // USB 2.0 §7.1.7.3: wait for the port to report enabled after reset (register wait).
            sleep_until(now() + 5_000_000);
        }
        if !enabled {
            let hprt = self.rd(HPRT0).unwrap_or(0);
            write(b"usbd: dwc2 port enable fail HPRT0=0x");
            write_hex8(hprt);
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
        let setup_bytes = setup.encode();
        let w_len = setup.w_length as usize;
        let data_len = core::cmp::min(w_len, data.len());
        let dir_in = setup.bm_request_type & DIR_DEVICE_TO_HOST != 0;

        unsafe {
            core::ptr::write_bytes(self.pool_va.add(pool::SETUP_OFF), 0, 8);
            core::ptr::copy_nonoverlapping(
                setup_bytes.as_ptr(),
                self.pool_va.add(pool::SETUP_OFF),
                8,
            );
        }

        let ep0 = Endpoint::ep0(addr);

        // SETUP (always DATA PID = SETUP, OUT).
        self.channel_xfer(
            CH_CTRL,
            ep0,
            self.ep0_mps,
            HCCHAR_EPTYPE_CTRL,
            false,
            PID_SETUP,
            pool::SETUP_OFF,
            8,
        )?;

        let mut actual = 0usize;
        if data_len > 0 {
            if !dir_in {
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        data.as_ptr(),
                        self.pool_va.add(pool::DATA_OFF),
                        data_len,
                    );
                }
            }
            let moved = self.channel_xfer(
                CH_CTRL,
                ep0,
                self.ep0_mps,
                HCCHAR_EPTYPE_CTRL,
                dir_in,
                PID_DATA1,
                pool::DATA_OFF,
                data_len,
            )?;
            actual = moved.len;
            if dir_in {
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        self.pool_va.add(pool::DATA_OFF),
                        data.as_mut_ptr(),
                        actual,
                    );
                }
            }
        }

        // STATUS: opposite of data direction (IN if no data / OUT data).
        let status_in = data_len == 0 || !dir_in;
        self.channel_xfer(
            CH_CTRL,
            ep0,
            self.ep0_mps,
            HCCHAR_EPTYPE_CTRL,
            status_in,
            PID_DATA1,
            pool::DATA_OFF,
            0,
        )?;

        Ok(Completion {
            status: TransferStatus::Ok,
            actual_len: actual,
        })
    }

    fn bulk_in(&mut self, ep: Endpoint, buf: &mut [u8]) -> Result<Completion, u64> {
        if ep.addr.0 != self.dev_addr || !ep.dir_in {
            return Err(8);
        }
        let actual = self.bulk_in_raw(buf).map_err(xfer_error_code)?;
        Ok(Completion {
            status: TransferStatus::Ok,
            actual_len: actual,
        })
    }

    fn bulk_out(&mut self, ep: Endpoint, buf: &[u8]) -> Result<Completion, u64> {
        if ep.addr.0 != self.dev_addr || ep.dir_in {
            return Err(8);
        }
        let actual = self.bulk_out_raw(buf).map_err(xfer_error_code)?;
        Ok(Completion {
            status: TransferStatus::Ok,
            actual_len: actual,
        })
    }
}

impl Dwc2 {
    /// Largest bulk transfer: the pool bounce buffer.
    pub(crate) const MAX_BULK: usize = pool::DATA_LEN;

    /// Sends `data` on the Bulk-Only OUT endpoint through the pool bounce buffer.
    pub(crate) fn bulk_out_raw(&mut self, data: &[u8]) -> Result<usize, XferError> {
        let msd = self.bulk_ready(data.len())?;
        unsafe {
            core::ptr::copy_nonoverlapping(
                data.as_ptr(),
                self.pool_va.add(pool::SECTOR_OFF),
                data.len(),
            );
        }
        let ep = Endpoint {
            addr: DeviceAddress(self.dev_addr),
            number: msd.bulk_out.number,
            dir_in: false,
        };
        let moved = self
            .channel_xfer(
                CH_BULK,
                ep,
                msd.bulk_out.max_packet,
                HCCHAR_EPTYPE_BULK,
                false,
                pid(self.bulk_out_toggle),
                pool::SECTOR_OFF,
                data.len(),
            )
            .map_err(xfer_error)?;
        self.bulk_out_toggle = self.bulk_out_toggle.after(moved.packets);
        Ok(moved.len)
    }

    /// Reads from the Bulk-Only IN endpoint through the pool bounce buffer.
    pub(crate) fn bulk_in_raw(&mut self, buf: &mut [u8]) -> Result<usize, XferError> {
        let msd = self.bulk_ready(buf.len())?;
        let ep = Endpoint {
            addr: DeviceAddress(self.dev_addr),
            number: msd.bulk_in.number,
            dir_in: true,
        };
        let moved = self
            .channel_xfer(
                CH_BULK,
                ep,
                msd.bulk_in.max_packet,
                HCCHAR_EPTYPE_BULK,
                true,
                pid(self.bulk_in_toggle),
                pool::SECTOR_OFF,
                buf.len(),
            )
            .map_err(xfer_error)?;
        self.bulk_in_toggle = self.bulk_in_toggle.after(moved.packets);
        unsafe {
            core::ptr::copy_nonoverlapping(
                self.pool_va.add(pool::SECTOR_OFF),
                buf.as_mut_ptr(),
                moved.len,
            );
        }
        Ok(moved.len)
    }

    /// `CLEAR_FEATURE(ENDPOINT_HALT)` and a DATA0 toggle reset for the endpoint of `dir`.
    pub(crate) fn clear_halt_ep(&mut self, dir: DataDir) -> Result<(), XferError> {
        let msd = self.msd.ok_or(XferError::Device)?;
        let ep = match dir {
            DataDir::None => return Ok(()),
            DataDir::In => msd.bulk_in,
            DataDir::Out => msd.bulk_out,
        };
        let setup = SetupPacket {
            bm_request_type: DIR_HOST_TO_DEVICE | REQ_RECIPIENT_ENDPOINT,
            b_request: REQ_CLEAR_FEATURE,
            w_value: FEATURE_ENDPOINT_HALT,
            w_index: ep.address as u16,
            w_length: 0,
        };
        let mut empty: [u8; 0] = [];
        self.control(DeviceAddress(self.dev_addr), &setup, &mut empty)
            .map_err(|_| XferError::Device)?;
        match dir {
            DataDir::In => self.bulk_in_toggle = DataToggle::Data0,
            _ => self.bulk_out_toggle = DataToggle::Data0,
        }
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
        self.control(DeviceAddress(self.dev_addr), &setup, &mut empty)
            .map_err(|_| XferError::Device)?;
        self.clear_halt_ep(DataDir::In)?;
        self.clear_halt_ep(DataDir::Out)
    }

    fn bulk_ready(&self, len: usize) -> Result<MsdInterface, XferError> {
        match self.msd {
            Some(msd) if self.configured && len != 0 && len <= pool::DATA_LEN => Ok(msd),
            _ => Err(XferError::Device),
        }
    }
}

fn xfer_error(code: u64) -> XferError {
    match code {
        ERR_STALL => XferError::Stall,
        ERR_TIMEOUT => XferError::Timeout,
        _ => XferError::Device,
    }
}

/// Maps a bulk failure to the old `u64` error codes of [`HostController`].
fn xfer_error_code(e: XferError) -> u64 {
    match e {
        XferError::Stall => ERR_STALL,
        XferError::Timeout => ERR_TIMEOUT,
        XferError::Device => 6,
    }
}

fn hc_base(ch: u8) -> u64 {
    0x500 + (ch as u64) * HC_STRIDE
}

/// `HCTSIZ` PID encoding of a data toggle.
fn pid(toggle: DataToggle) -> u32 {
    match toggle {
        DataToggle::Data0 => PID_DATA0,
        DataToggle::Data1 => PID_DATA1,
    }
}
