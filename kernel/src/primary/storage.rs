//! Read-only Pi 4 storage diagnostics, CPU0 only before address-space cloning.
use core::arch::asm;
use kernel::bsp::uart::{hex_nibble, put_u64_decimal as dec, puts};
fn ticks() -> u64 {
    let n;
    unsafe { asm!("isb","mrs {},cntpct_el0",out(reg)n) }
    n
}
fn span(ms: u64) -> u64 {
    let hz: u64;
    unsafe { asm!("mrs {},cntfrq_el0",out(reg)hz) }
    hz * ms / 1000
}
fn delay(ms: u64) {
    let start = ticks();
    let n = span(ms);
    while ticks().wrapping_sub(start) < n {
        core::hint::spin_loop()
    }
}
fn hex(v: u32) {
    for i in (0..8).rev() {
        hex_nibble(((v >> (4 * i)) & 15) as u8)
    }
    puts(" ")
}
struct Io(u64);
impl Io {
    fn r(&self, o: u64) -> u32 {
        unsafe {
            let x = ((self.0 + o) as *const u32).read_volatile();
            asm!("dsb sy");
            x
        }
    }
    fn w(&self, o: u64, x: u32) {
        unsafe {
            ((self.0 + o) as *mut u32).write_volatile(x);
            asm!("dsb sy")
        }
    }
    fn wait(&self, o: u64, mask: u32, val: u32) -> Option<()> {
        let start = ticks();
        let limit = span(200);
        while self.r(o) & mask != val {
            if ticks().wrapping_sub(start) > limit {
                return None;
            }
        }
        Some(())
    }
    fn cmd(&self, id: u32, arg: u32, flags: u32) -> Option<u32> {
        self.wait(0x24, 1, 0)?;
        self.w(0x30, u32::MAX);
        self.w(8, arg);
        self.w(12, (id << 24) | (flags << 16));
        let start = ticks();
        let limit = span(200);
        loop {
            let s = self.r(0x30);
            if s & 0xffff8000 != 0 || ticks().wrapping_sub(start) > limit {
                puts("SD CMD");
                dec(id as u64);
                puts(" status ");
                hex(s);
                return None;
            }
            if s & 1 != 0 {
                break;
            }
        }
        Some(self.r(16))
    }
    fn sd(&self) -> Option<u64> {
        // SDHCI software reset, no DMA, polled interrupts, identification clock.
        self.w(0x2c, 1 << 24);
        self.wait(0x2c, 1 << 24, 0)?;
        self.w(0x28, 0x0f00);
        let mhz = (self.r(0x40) >> 8) & 255;
        let div = if mhz == 0 {
            1023
        } else {
            (mhz * 5).div_ceil(4)
        };
        let clock = ((div & 255) << 8) | ((div >> 8) << 6) | (14 << 16) | 1;
        self.w(0x2c, clock);
        self.wait(0x2c, 2, 2)?;
        self.w(0x2c, clock | 4);
        self.w(0x38, 0);
        self.w(0x34, 0x03ff003f);
        delay(5);
        self.cmd(0, 0, 0)?;
        delay(2);
        const R1: u32 = 0x1a;
        const R2: u32 = 9;
        if self.cmd(8, 0x1aa, R1)? & 0xfff != 0x1aa {
            return None;
        }
        let start = ticks();
        let timeout = span(1500);
        loop {
            self.cmd(55, 0, R1)?;
            let ocr = self.cmd(41, 0x40ff8000, 2)?;
            if ocr >> 31 != 0 {
                break;
            }
            if ticks().wrapping_sub(start) > timeout {
                return None;
            }
            delay(10)
        }
        self.cmd(2, 0, R2)?;
        let rca = self.cmd(3, 0, R1)? & 0xffff0000;
        if rca == 0 {
            return None;
        }
        self.cmd(9, rca, R2)?;
        let mut csd = 0u128;
        for i in (0..4).rev() {
            csd = (csd << 32) | self.r(16 + i * 4) as u128;
        }
        kernel::controller::sd_blocks(csd << 8)
    }
}
pub(super) fn probe(blob: &[u8]) {
    use kernel::controller::controller;
    puts("storage: ");
    if let Some(c) =
        controller(blob, b"brcm,bcm2711-emmc2").filter(|c| c.len >= 0x44 && c.base & 3 == 0)
    {
        if unsafe { kernel::bsp::mmu::map_device_block_2m(c.base & !0x1fffff) }.is_ok() {
            let io = Io(c.base);
            puts("emmc2 ");
            hex(c.base as u32);
            if let Some(n) = io.sd() {
                puts("microSD blocks512=");
                dec(n)
            } else {
                puts("no CSD")
            }
        }
    }
    puts("\n");
    if let Some(c) =
        controller(blob, b"brcm,bcm2711-pcie").filter(|c| c.len >= 0x9214 && c.base & 3 == 0)
    {
        if unsafe { kernel::bsp::mmu::map_device_block_2m(c.base & !0x1fffff) }.is_ok() {
            let io = Io(c.base);
            if pci(&io, c, blob).is_none() {
                puts("pcie: no usable xHCI\n")
            }
        }
    }
}
use core::sync::atomic::{AtomicU64, Ordering::*};
static BASE: AtomicU64 = AtomicU64::new(0);
static SIZE: AtomicU64 = AtomicU64::new(0);
static IRQ: AtomicU64 = AtomicU64::new(0);
static DMA_BUS: AtomicU64 = AtomicU64::new(0);
pub(crate) fn dma_bus() -> u64 {
    DMA_BUS.load(Acquire)
}
static DMA: AtomicU64 = AtomicU64::new(0);
pub(crate) fn bar() -> Option<(u64, u64, u32)> {
    let b = BASE.load(Acquire);
    (b != 0).then(|| (b, SIZE.load(Relaxed), IRQ.load(Relaxed) as u32))
}
pub(crate) fn dma_limit() -> u64 {
    DMA.load(Acquire)
}
fn word(s: &[u8]) -> u32 {
    u32::from_be_bytes(s[..4].try_into().unwrap())
}
fn pair(s: &[u8]) -> u64 {
    u64::from_be_bytes(s[..8].try_into().unwrap())
}
fn pci(io: &Io, c: kernel::controller::Controller, blob: &[u8]) -> Option<()> {
    // PCI address (3 cells), SCB CPU address (2), extent (2).
    puts("pcie: ranges ");
    for x in c.ranges.chunks_exact(4) {
        hex(word(x))
    }
    puts(" dma ");
    for x in c.dma.chunks_exact(4) {
        hex(word(x))
    }
    puts("\n");
    let mem = c.ranges.chunks_exact(28).find(|r| word(r) >> 24 & 3 == 2)?;
    let bus = pair(&mem[4..]);
    let cpu = pair(&mem[12..]);
    let len = pair(&mem[20..]);
    let end = cpu.checked_add(len.checked_sub(1)?)?;
    let limit = bus.checked_add(len - 1)?;
    if (bus | cpu | len) & 0xfffff != 0 || limit > u32::MAX as u64 || end >= 1 << 40 {
        return None;
    }
    let dma = c
        .dma
        .chunks_exact(28)
        .find(|r| word(r) >> 24 & 3 == 2 && pair(&r[12..]) == 0)?;
    let dma_bus = pair(&dma[4..]);
    let bytes = pair(&dma[20..]);
    let bits = bytes.checked_next_power_of_two()?.ilog2();
    if dma_bus & ((1u64.checked_shl(bits)?) - 1) != 0 {
        return None;
    }
    if !(21..=32).contains(&bits) {
        return None;
    }
    // BCM2711 reset controller: release bridge, wake SERDES, then release PERST#.
    io.w(0x9210, io.r(0x9210) & !2);
    delay(1);
    io.w(0x4204, io.r(0x4204) & !(1 << 27));
    delay(1);
    io.w(
        0x4008,
        (io.r(0x4008) & !0xf8300000) | 0x3000 | ((bits - 15) << 27),
    );
    for o in [0x402c, 0x403c] {
        io.w(o, io.r(o) & !31)
    }
    io.w(0x4034, dma_bus as u32 | (bits - 15));
    io.w(0x4038, (dma_bus >> 32) as u32);
    io.w(0x400c, bus as u32);
    io.w(0x4010, 0);
    io.w(
        0x4070,
        ((cpu >> 16) as u32 & 0xfff0) | (end as u32 & 0xfff00000),
    );
    io.w(0x4080, (cpu >> 32) as u32);
    io.w(0x4084, (end >> 32) as u32);
    io.w(0x9210, io.r(0x9210) & !1);
    delay(120);
    puts("pcie: link ");
    hex(io.r(0x4068));
    puts("\n");
    io.wait(0x4068, 0xb0, 0xb0)?;
    // Single downstream link: allocate the next bus after the root.
    let secondary = (io.r(0x18) & 255).checked_add(1)?;
    if secondary > 255 {
        return None;
    }
    io.w(0x18, (secondary << 16) | (secondary << 8) | (secondary - 1));
    io.w(
        0x20,
        ((bus >> 16) as u32 & 0xfff0) | (limit as u32 & 0xfff00000),
    );
    io.w(4, (io.r(4) & 0xffff) | 6);
    io.w(0x9000, secondary << 20);
    let ep = Io(io.0 + 0x8000);
    puts("pcie: endpoint ");
    hex(ep.r(0));
    hex(ep.r(8));
    if ep.r(8) >> 8 != 0x0c0330 || ep.r(0x10) & 7 != 4 {
        return None;
    }
    if ep.r(0) == 0x34831106 {
        notify(blob, secondary << 20)?;
        delay(100);
        io.w(0x9000, secondary << 20);
    }
    let pin = (ep.r(0x3c) >> 8) & 255;
    let row = c
        .interrupts
        .chunks_exact(32)
        .find(|r| word(&r[12..]) == pin && word(&r[20..]) == 0)?;
    let irq = word(&row[24..]).checked_add(32)?;
    if irq >= 1020 || pin == 0 {
        return None;
    }
    let cmd = ep.r(4) & 0xffff;
    ep.w(4, cmd & !6);
    let old = ep.r(0x10);
    ep.w(0x10, u32::MAX);
    let size = (!(ep.r(0x10) & !15)).wrapping_add(1) as u64;
    ep.w(0x10, old);
    if size < 4096 || !size.is_power_of_two() || size > len.min(1 << 21) || bus % size != 0 {
        return None;
    }
    unsafe { kernel::bsp::mmu::map_device_block_2m(cpu & !0x1fffff) }.ok()?;
    ep.w(0x14, 0);
    ep.w(0x10, bus as u32);
    ep.w(4, (cmd | 6) & !0x400);
    puts("BAR size=");
    dec(size);
    puts(" irq=");
    dec(irq as u64);
    puts(" caps ");
    let x = Io(cpu);
    hex(x.r(0));
    hex(x.r(4));
    puts("\n");
    if x.r(0) == u32::MAX || x.r(0) & 255 < 0x20 {
        return None;
    }
    SIZE.store(size, Relaxed);
    IRQ.store(irq as u64, Relaxed);
    DMA_BUS.store(dma_bus, Release);
    DMA.store(bytes, Release);
    BASE.store(cpu, Release);
    Some(())
}

// Isolated cache line; keep the buffer reserved even if firmware times out.
#[repr(align(64))]
struct Request([u32; 16]);
static mut MSG: Request = Request([0; 16]);
fn notify(blob: &[u8], address: u32) -> Option<()> {
    let node = kernel::controller::controller(blob, b"brcm,bcm2835-mbox")?;
    if node.len < 0x40 || node.base & 3 != 0 {
        return None;
    }
    unsafe { kernel::bsp::mmu::map_device_block_2m(node.base & !0x1fffff) }.ok()?;
    let io = Io(node.base);
    let p = &raw mut MSG;
    let token = u32::try_from(kernel::dma_range(blob, b"/soc")?.to_bus(p as u64, 64)?).ok()? | 8;
    unsafe {
        p.write_volatile(Request([
            28, 0, 0x30058, 4, 4, address, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ]));
        asm!("dc civac, {}","dsb sy",in(reg)p)
    }
    io.wait(0x38, 1 << 31, 0)?;
    io.w(0x20, token);
    let start = ticks();
    let n = span(1000);
    while ticks().wrapping_sub(start) < n {
        if io.r(0x18) & (1 << 30) == 0 && io.r(0) == token {
            unsafe { asm!("dc ivac, {}","dsb sy",in(reg)p) }
            let resp = unsafe { p.read_volatile() }.0;
            puts("pcie: firmware ");
            hex(resp[1]);
            hex(resp[4]);
            puts("\n");
            return (resp[1] == 1 << 31 && resp[4] >> 31 == 1).then_some(());
        }
    }
    None
}
