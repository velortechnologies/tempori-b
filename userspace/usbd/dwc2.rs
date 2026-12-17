//! DWC2 (Synopsys DesignWare USB 2.0 OTG) host backend for BCM283x /
//! QEMU `raspi3ap`.
//!
//! Buffer-DMA host channels via mediated [`UsbHost`] MMIO. Completions are
//! **polled** (`HCINT.CHH`) — Zero's IRQ model is BCM2836 local; EL0 has no
//! USB wait edge yet. HCDMA uses the BCM2836 VideoCore bus alias
//! (`PA | 0xC000_0000`). Success ends with `usbd: bot sector0 OK` only when
//! `TEMPORI-USB-SECTOR0` matches.

use crate::enumerate::{self, CONFIG_BUF_LEN};
use crate::log::{write_dec, write_hex8, write_msd};
use tempori::driver::UsbHost;
use tempori::dynamic::sleep_until;
use tempori::process::now;
use tempori::write;
use tempori_usb::bot::{Cbw, Csw, SECTOR_SIZE, sector0_matches};
use tempori_usb::descriptor::{self, MsdInterface};
use tempori_usb::hc::{
    Completion, DIR_DEVICE_TO_HOST, DIR_HOST_TO_DEVICE, DeviceAddress, Endpoint, HostController,
    PortId, SetupPacket, TransferStatus,
};

/// BCM2835/2836/2837 (and Zero 2 W / QEMU raspi3*) USB DWC2 register base.
pub const MMIO_BASE: usize = 0x3f98_0000;

/// VideoCore / GPU bus alias for BCM2836/2837 DMA masters (raspi3ap / Zero 2 W).
const BUS_ALIAS: u32 = 0xC000_0000;

// Core
const GAHBCFG: u64 = 0x008;
const GUSBCFG: u64 = 0x00c;
const GRSTCTL: u64 = 0x010;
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

const GINTSTS_HCHINT: u32 = 1 << 25;
const GINTSTS_PRTINT: u32 = 1 << 24;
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

/// Full-speed EP0 packet size, valid for the first 8-byte GET_DESCRIPTOR at address 0.
const EP0_MPS_INITIAL: u16 = 8;
const REQ_SET_ADDRESS: u8 = 5;
const REQ_SET_CONFIGURATION: u8 = 9;

/// DMA scratch inside the USB pool (page 0).
mod pool {
    pub const SETUP_OFF: usize = 0x00;
    pub const DATA_OFF: usize = 0x40;
    pub const CBW_OFF: usize = 0x300;
    pub const CSW_OFF: usize = 0x340;
    pub const SECTOR_OFF: usize = 0x400;
    pub const PAGE_LEN: usize = 0x1000;
}

/// DWC2 host controller with mediated MMIO + pool DMA buffers.
pub struct Dwc2 {
    host: UsbHost,
    pool_va: *mut u8,
    /// Address assigned to the MSC (0 until SET_ADDRESS).
    dev_addr: u8,
    ep0_mps: u16,
    /// DATA0/DATA1 for bulk OUT / IN (HCTSIZ PID encoding).
    bulk_out_pid: u32,
    bulk_in_pid: u32,
    configured: bool,
    /// Bulk-Only interface parsed from the configuration descriptor.
    msd: Option<MsdInterface>,
}

impl Dwc2 {
    pub const fn new_stub() -> StubDwc2 {
        StubDwc2 {
            mmio_base: MMIO_BASE,
        }
    }

    /// Core + port bring-up, hard-coded QEMU MSD enum, BOT READ(10) LBA0.
    pub fn bring_up(host: UsbHost, pool_va: *mut u8) -> Result<Self, u64> {
        let snps = host.read(0, GSNPSID)?;
        write(b"usbd: dwc2 GSNPSID=0x");
        write_hex8(snps);
        write(b"\n");

        let mut hc = Self {
            host,
            pool_va,
            dev_addr: 0,
            ep0_mps: EP0_MPS_INITIAL,
            bulk_out_pid: PID_DATA0,
            bulk_in_pid: PID_DATA0,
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
        hc.bulk_out_pid = PID_DATA0;
        hc.bulk_in_pid = PID_DATA0;
        write(b"usbd: dwc2 configured\n");

        hc.bot_read10_lba0()?;
        Ok(hc)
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
                sleep_until(now() + 1_000_000);
            }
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

    fn bot_read10_lba0(&mut self) -> Result<(), u64> {
        if !self.configured {
            return Err(8);
        }
        // Clear unit attention after attach (QEMU SCSI).
        let _ = self.bot_command(&Cbw::test_unit_ready(1), None);
        let mut sense = [0u8; 18];
        let _ = self.bot_command(&Cbw::request_sense(2, 18), Some((&mut sense, true)));
        let _ = self.bot_command(&Cbw::test_unit_ready(3), None);

        let mut sector = [0u8; SECTOR_SIZE];
        let mut ok = false;
        for attempt in 0..3u32 {
            let tag = 10 + attempt;
            match self.bot_command(&Cbw::read10(tag, 0, 1), Some((&mut sector, true))) {
                Ok(csw) if csw.passed(tag) && sector0_matches(&sector) => {
                    ok = true;
                    break;
                }
                Ok(csw) => {
                    write(b"usbd: dwc2 CSW status=");
                    write_dec(csw.b_csw_status as u32);
                    write(b" attempt=");
                    write_dec(attempt);
                    write(b"\n");
                    let mut sense = [0u8; 18];
                    let _ = self.bot_command(
                        &Cbw::request_sense(20 + attempt, 18),
                        Some((&mut sense, true)),
                    );
                }
                Err(e) => {
                    write(b"usbd: dwc2 BOT xfer err=");
                    write_dec(e as u32);
                    write(b"\n");
                    return Err(e);
                }
            }
        }
        if !ok {
            write(b"usbd: dwc2 sector0 mismatch or CSW fail\n");
            return Err(6);
        }
        write(b"usbd: bot sector0 OK\n");
        crate::publish_vfs_stub();
        Ok(())
    }

    fn bot_command(&mut self, cbw: &Cbw, data: Option<(&mut [u8], bool)>) -> Result<Csw, u64> {
        let msd = self.msd.ok_or(8u64)?;
        let cbw_bytes = cbw.encode();
        unsafe {
            core::ptr::write_bytes(self.pool_va, 0, pool::PAGE_LEN);
            core::ptr::copy_nonoverlapping(
                cbw_bytes.as_ptr(),
                self.pool_va.add(pool::CBW_OFF),
                Cbw::LEN,
            );
        }

        let ep_out = Endpoint {
            addr: DeviceAddress(self.dev_addr),
            number: msd.bulk_out.number,
            dir_in: false,
        };
        let ep_in = Endpoint {
            addr: DeviceAddress(self.dev_addr),
            number: msd.bulk_in.number,
            dir_in: true,
        };

        // CBW OUT from pool.
        self.channel_xfer(
            CH_BULK,
            ep_out,
            msd.bulk_out.max_packet,
            HCCHAR_EPTYPE_BULK,
            false,
            self.bulk_out_pid,
            pool::CBW_OFF,
            Cbw::LEN,
        )?;
        self.bulk_out_pid = toggle_pid(self.bulk_out_pid);

        if let Some((buf, dir_in)) = data {
            let len = buf.len();
            if len == 0 || len > 1024 {
                return Err(3);
            }
            if dir_in {
                self.channel_xfer(
                    CH_BULK,
                    ep_in,
                    msd.bulk_in.max_packet,
                    HCCHAR_EPTYPE_BULK,
                    true,
                    self.bulk_in_pid,
                    pool::SECTOR_OFF,
                    len,
                )?;
                self.bulk_in_pid = toggle_pid(self.bulk_in_pid);
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        self.pool_va.add(pool::SECTOR_OFF),
                        buf.as_mut_ptr(),
                        len,
                    );
                }
            } else {
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        buf.as_ptr(),
                        self.pool_va.add(pool::SECTOR_OFF),
                        len,
                    );
                }
                self.channel_xfer(
                    CH_BULK,
                    ep_out,
                    msd.bulk_out.max_packet,
                    HCCHAR_EPTYPE_BULK,
                    false,
                    self.bulk_out_pid,
                    pool::SECTOR_OFF,
                    len,
                )?;
                self.bulk_out_pid = toggle_pid(self.bulk_out_pid);
            }
        }

        self.channel_xfer(
            CH_BULK,
            ep_in,
            msd.bulk_in.max_packet,
            HCCHAR_EPTYPE_BULK,
            true,
            self.bulk_in_pid,
            pool::CSW_OFF,
            Csw::LEN,
        )?;
        self.bulk_in_pid = toggle_pid(self.bulk_in_pid);

        let mut csw_buf = [0u8; Csw::LEN];
        unsafe {
            core::ptr::copy_nonoverlapping(
                self.pool_va.add(pool::CSW_OFF),
                csw_buf.as_mut_ptr(),
                Csw::LEN,
            );
        }
        Csw::decode(&csw_buf)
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
    ) -> Result<usize, u64> {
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
        self.wr(base + HCINTMSK, HCINT_CHH | HCINT_XFRC)?;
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
            return Ok(actual);
        }
        if hcint & HCINT_STALL != 0 {
            write(b"usbd: dwc2 STALL ch=");
            write_dec(ch as u32);
            write(b"\n");
            return Err(5);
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

    fn wait_ch_halt(&mut self, ch: u8) -> Result<u32, u64> {
        let base = hc_base(ch);
        for _ in 0..5000 {
            // Ack port / channel global ints so the core keeps moving.
            let gst = self.rd(GINTSTS)?;
            if gst & GINTSTS_PRTINT != 0 {
                let hprt = self.rd(HPRT0)?;
                self.wr(HPRT0, hprt & !HPRT0_W1C | (hprt & HPRT0_W1C))?;
            }
            if gst & GINTSTS_HCHINT != 0 {
                self.wr(GINTSTS, GINTSTS_HCHINT)?;
            }

            let hcint = self.rd(base + HCINT)?;
            if hcint & HCINT_CHH != 0 {
                self.wr(base + HCINT, HCINT_ALL)?;
                // Ensure channel disabled.
                let hcchar = self.rd(base + HCCHAR)?;
                if hcchar & HCCHAR_CHENA != 0 {
                    self.wr(base + HCCHAR, (hcchar | HCCHAR_CHDIS) & !HCCHAR_CHENA)?;
                }
                return Ok(hcint);
            }
            sleep_until(now() + 200_000);
        }
        write(b"usbd: dwc2 ch timeout\n");
        // Best-effort halt.
        let hcchar = self.rd(base + HCCHAR).unwrap_or(0);
        let _ = self.wr(base + HCCHAR, hcchar | HCCHAR_CHDIS | HCCHAR_CHENA);
        Err(6)
    }

    fn dma_bus(&self, off: usize) -> Result<u32, u64> {
        // `UsbHost::bus_addr` requires a page-aligned pool offset; fold the
        // within-page byte offset into the returned PA.
        let page = off & !0xfff;
        let within = (off & 0xfff) as u64;
        let pa = self.host.bus_addr(page, 4096)?;
        Ok(((pa + within) as u32) | BUS_ALIAS)
    }

    fn rd(&self, off: u64) -> Result<u32, u64> {
        self.host.read(0, off)
    }

    fn wr(&self, off: u64, val: u32) -> Result<(), u64> {
        self.host.write(0, off, val)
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
        sleep_until(now() + 10_000_000);

        // Clear connect-detect if latched, then assert reset ≥50 ms.
        let h = self.rd(HPRT0)?;
        if h & HPRT0_CONNDET != 0 {
            self.wr(HPRT0, (h & !HPRT0_W1C) | HPRT0_CONNDET)?;
        }
        self.hprt_rmw(0, HPRT0_RST)?;
        sleep_until(now() + 60_000_000);
        self.hprt_rmw(HPRT0_RST, 0)?;
        sleep_until(now() + 10_000_000);

        // Pulse W1C enable-change / connect-det so QEMU re-latches PED
        // (eggman / raspi3 bare-metal sequence).
        self.wr(HPRT0, HPRT0_PWR | HPRT0_ENCHNG | HPRT0_CONNDET)?;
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
            actual = self.channel_xfer(
                CH_CTRL,
                ep0,
                self.ep0_mps,
                HCCHAR_EPTYPE_CTRL,
                dir_in,
                PID_DATA1,
                pool::DATA_OFF,
                data_len,
            )?;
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
        let len = buf.len();
        if len == 0 || len > 1024 {
            return Err(3);
        }
        let mps = self.msd.ok_or(8u64)?.bulk_in.max_packet;
        let actual = self.channel_xfer(
            CH_BULK,
            ep,
            mps,
            HCCHAR_EPTYPE_BULK,
            true,
            self.bulk_in_pid,
            pool::SECTOR_OFF,
            len,
        )?;
        self.bulk_in_pid = toggle_pid(self.bulk_in_pid);
        unsafe {
            core::ptr::copy_nonoverlapping(
                self.pool_va.add(pool::SECTOR_OFF),
                buf.as_mut_ptr(),
                actual,
            );
        }
        Ok(Completion {
            status: TransferStatus::Ok,
            actual_len: actual,
        })
    }

    fn bulk_out(&mut self, ep: Endpoint, buf: &[u8]) -> Result<Completion, u64> {
        let len = buf.len();
        if len == 0 || len > 1024 {
            return Err(3);
        }
        unsafe {
            core::ptr::copy_nonoverlapping(buf.as_ptr(), self.pool_va.add(pool::SECTOR_OFF), len);
        }
        let mps = self.msd.ok_or(8u64)?.bulk_out.max_packet;
        let actual = self.channel_xfer(
            CH_BULK,
            ep,
            mps,
            HCCHAR_EPTYPE_BULK,
            false,
            self.bulk_out_pid,
            pool::SECTOR_OFF,
            len,
        )?;
        self.bulk_out_pid = toggle_pid(self.bulk_out_pid);
        Ok(Completion {
            status: TransferStatus::Ok,
            actual_len: actual,
        })
    }
}

/// Local stub used when bind fails (no grant / no live window).
pub struct StubDwc2 {
    pub mmio_base: usize,
}

impl HostController for StubDwc2 {
    fn port_reset(&mut self, _port: PortId) -> Result<(), u64> {
        Err(8)
    }

    fn control(
        &mut self,
        _addr: DeviceAddress,
        _setup: &SetupPacket,
        _data: &mut [u8],
    ) -> Result<Completion, u64> {
        Err(8)
    }

    fn bulk_in(&mut self, _ep: Endpoint, _buf: &mut [u8]) -> Result<Completion, u64> {
        Err(8)
    }

    fn bulk_out(&mut self, _ep: Endpoint, _buf: &[u8]) -> Result<Completion, u64> {
        Err(8)
    }
}

fn hc_base(ch: u8) -> u64 {
    0x500 + (ch as u64) * HC_STRIDE
}

fn toggle_pid(pid: u32) -> u32 {
    if pid == PID_DATA0 {
        PID_DATA1
    } else {
        PID_DATA0
    }
}
