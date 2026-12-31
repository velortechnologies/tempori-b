//! Trusted, synchronous boot programs before GIC/scheduler initialization.
use crate::{native, sysno};
use core::cell::Cell;
use core::{arch::asm, ptr};
use kernel::bsp::{aspace, mmu, uart};
use kernel::ramfs::{Dir, RamFs};
const BASE: u64 = aspace::USER_GIB4_BASE;
const PAGE: usize = 4096;
mod server;
use crate::space::{SP, Slot, Space};
// Authority follows the immutable RAMFS image, never PATH or argv[0].
fn console_tool(fs: &RamFs<'_>, image: &[u8]) -> &'static [u8] {
    const TOOLS: &[&[u8]] = &[
        b"/bin/netstat",
        b"/bin/ping",
        b"/bin/nc",
        b"/bin/nslookup",
        b"/bin/ps",
        b"/bin/ip",
        b"/bin/start",
        b"/bin/restart",
        b"/bin/enable",
        b"/bin/imu",
        b"/bin/gpiotest",
        b"/bin/wifiprobe",
        b"/bin/wifijoin",
        b"/bin/ecprobe",
        b"/bin/ecat-ctl",
        b"/bin/encoder",
        b"/bin/motor-demo",
    ];
    TOOLS
        .iter()
        .copied()
        .find(|p| fs.read(p).is_ok_and(|bin| ptr::eq(bin, image)))
        .unwrap_or(b"")
}
#[cfg(feature = "smp")]
fn console_allowed(tool: &[u8], op: u64) -> bool {
    match tool {
        b"/bin/ping" => matches!(op,100..=104|107..=123),
        b"/bin/nslookup" => matches!(op,100..=102|104|107..=123),
        b"/bin/netstat" => matches!(op, 125 | 126),
        b"/bin/nc" => matches!(op,100..=102|104..=124),
        b"/bin/ps" => matches!(op, 16..=21),
        b"/bin/ip" => matches!(op, 92 | 93 | 144..=159 | 180..=254),
        b"/bin/start" => matches!(op, 4 | 5 | 43 | 50..=59 | 70..=79),
        b"/bin/restart" => matches!(op, 6 | 7 | 60..=69),
        b"/bin/enable" => matches!(op, 2 | 3),
        b"/bin/imu" => op == 41,
        b"/bin/gpiotest" => op == 42,
        b"/bin/wifiprobe" => op == 44,
        b"/bin/wifijoin" => matches!(op, 46..=48 | 128..=143),
        b"/bin/ecprobe" => matches!(op, 45 | 80..=89),
        b"/bin/ecat-ctl" => matches!(op, 90 | 91 | 160..=175),
        b"/bin/encoder" => matches!(op, 94 | 95),
        b"/bin/motor-demo" => matches!(op, 96..=98),
        _ => false,
    }
}
struct Context<'a> {
    fs: &'a RamFs<'a>,
    slot: Slot,
    child: bool,
    cwd: Cell<Dir>,
    server: Option<&'a server::Server>,
    identity: u64,
    can_manage_bare: bool,
    console_tool: &'static [u8],
    reply: Cell<Option<i64>>,
    sdk_path: Cell<[u8; 256]>,
}
unsafe extern "C" {
    fn enter_init(pc: u64, sp: u64, fs: *const ()) -> u64;
}

fn copy_in(slot: Slot, addr: u64, len: u64, dst: &mut [u8; 256]) -> Result<usize, u64> {
    if len > 256 {
        return Err((-22i64) as u64);
    }
    slot.transfer(addr, dst.as_mut_ptr(), len as usize, false)
        .ok_or((-14i64) as u64)?;
    Ok(len as usize)
}

fn write(slot: Slot, addr: u64, len: u64) -> u64 {
    let mut buf = [0; 256];
    match copy_in(slot, addr, len, &mut buf) {
        Ok(n) => {
            for &b in &buf[..n] {
                uart::putb(b);
            }
            len
        }
        Err(e) => e,
    }
}

// One child per call. Only RW mappings are writable. Return byte count, zero
// at EOF or negative errno. The bit 16 of the result marks a dir.
fn readdir(ctx: &Context<'_>, regs: &[u64; 20]) -> u64 {
    let mut buf = [0; 256];
    let len = match copy_in(ctx.slot, regs[0], regs[1], &mut buf) {
        Ok(n) => n,
        Err(e) => return e,
    };
    let mut entries = match ctx.fs.read_dir_at(ctx.cwd.get(), &buf[..len]) {
        Ok(it) => it,
        Err("ramfs: not a directory") => return (-20i64) as u64,
        Err(_) => return (-2i64) as u64,
    };
    if regs[2] >= kernel::ramfs::MAX_NODES as u64 {
        return 0;
    }
    let Some(entry) = entries.nth(regs[2] as usize) else {
        return 0;
    };
    match copy_out(ctx.slot, regs[3], regs[4], entry.name) {
        Ok(n) => n | (u64::from(entry.is_dir) << 16),
        Err(e) => e,
    }
}

fn copy_out(slot: Slot, addr: u64, capacity: u64, data: &[u8]) -> Result<u64, u64> {
    let fault = (-14i64) as u64;
    if capacity < data.len() as u64 {
        return Err((-34i64) as u64);
    }
    slot.transfer(addr, data.as_ptr().cast_mut(), data.len(), true)
        .ok_or(fault)?;
    Ok(data.len() as u64)
}

fn fs_call(ctx: &Context<'_>, regs: &[u64; 20]) -> u64 {
    let mut buf = [0; 256];
    let len = match copy_in(ctx.slot, regs[0], regs[1], &mut buf) {
        Ok(n) => n,
        Err(e) => return e,
    };
    let path = &buf[..len];
    let cwd = ctx.cwd.get();
    let result = if regs[8] == sysno::RAMFS_CHDIR {
        ctx.fs.directory(cwd, path).map(|dir| {
            ctx.cwd.set(dir);
            0
        })
    } else {
        ctx.fs.read_at(cwd, path).map(|data| {
            let rest = data.get(regs[2] as usize..).unwrap_or_default();
            let n = rest.len().min(256).min(regs[4] as usize);
            if n == 0 {
                return 0;
            }
            copy_out(ctx.slot, regs[3], regs[4], &rest[..n]).unwrap_or_else(|e| e)
        })
    };
    match result {
        Ok(n) => n,
        Err("ramfs: not a directory") => (-20i64) as u64,
        Err("ramfs: is a directory") => (-21i64) as u64,
        Err(_) => (-2i64) as u64,
    }
}

// x19..x29 are preserved by AAPCS. Nonzero result unwinds to enter_init's caller.
#[deny(unreachable_patterns)]
#[unsafe(no_mangle)]
extern "C" fn dispatch_init(regs: &mut [u64; 20], esr: u64, raw: *const Context<'_>) -> u64 {
    #[cfg(feature = "smp")]
    if raw.is_null() {
        return crate::primary::job_call(regs, esr);
    }
    // enter_init saves the live launch context on the private EL1 stack.
    let ctx = unsafe { &*raw };
    if esr >> 26 != 0x15 {
        uart::puts("el0: exception ESR=");
        uart::put_u64_decimal(esr);
        uart::puts("\n");
        return 2;
    }
    regs[0] = match (esr & 0xffff, regs[8]) {
        (native::GATE, sysno::WRITE) => write(ctx.slot, regs[0], regs[1]),
        (native::GATE, sysno::EXIT) => return if regs[0] == 0 { 1 } else { 3 },
        #[cfg(feature = "smp")]
        (native::GATE, sysno::boot::CONSOLE_REQUEST)
            if ctx.identity == 2
                && (regs[0] == 40 || (176..=254).contains(&regs[0]))
                && crate::primary::dynamic::console::ENABLE
                    .load(core::sync::atomic::Ordering::Acquire)
                    != 0 =>
        {
            crate::primary::dynamic::console::rpc(regs[0])
        }
        #[cfg(feature = "smp")]
        (native::GATE, sysno::boot::CONSOLE_REQUEST)
            if ctx.server.is_some() && console_allowed(ctx.console_tool, regs[0]) =>
        {
            crate::primary::dynamic::console::rpc(regs[0])
        }
        #[cfg(feature = "smp")]
        (native::GATE, sysno::BARE_CONTROL) if ctx.can_manage_bare => {
            let mut path = [0; 256];
            let n = if regs[1] == 1 {
                match copy_in(ctx.slot, regs[2], regs[3], &mut path) {
                    Ok(n) => n,
                    Err(e) => return e,
                }
            } else {
                0
            };
            crate::secondary::control(ctx.fs, regs[0] as usize, regs[1], &path[..n]) as u64
        }
        (native::GATE, sysno::VFS_REPLY) if ctx.identity == 2 => {
            ctx.reply.set(Some(regs[0] as i64));
            return 1;
        }
        #[cfg(feature = "smp")]
        (native::GATE, sysno::FD_INSPECT) if ctx.identity == 2 => {
            let mut out = [0; 256];
            match crate::primary::dynamic::bpoll::inspect(regs[0], regs[1], regs[2], &mut out) {
                Ok(0) => 0,
                Ok(n) => copy_out(ctx.slot, regs[3], regs[4], &out[..n]).unwrap_or_else(|e| e),
                Err(e) => e as u64,
            }
        }
        (native::GATE, sysno::VFS_READ_DIR | sysno::VFS_READ | sysno::VFS_READLINK) => {
            ctx.server.map_or(native::ENOSYS, |s| s.rpc(ctx, regs))
        }
        (native::GATE, sysno::READ_BYTE) if ctx.identity != 2 => u64::from(uart::read_byte()),
        (native::GATE, sysno::RAMFS_READ_DIR) => readdir(ctx, regs),
        // Opaque inherited SDK state. Never consulted for kernel permission checks.
        (native::GATE, sysno::boot::SDK_PATH_GET) => {
            copy_out(ctx.slot, regs[0], 256, &ctx.sdk_path.get()).unwrap_or_else(|e| e)
        }
        (native::GATE, sysno::boot::SDK_PATH_SET) => {
            let mut path = [0; 256];
            match copy_in(ctx.slot, regs[0], 256, &mut path) {
                Ok(_) => {
                    ctx.sdk_path.set(path);
                    0
                }
                Err(e) => e,
            }
        }
        #[cfg(feature = "smp")]
        (native::GATE, sysno::boot::SHELL_METRIC) => crate::primary::shell_metric(regs[0], regs[1]),
        #[cfg(not(feature = "smp"))]
        (native::GATE, sysno::boot::SHELL_METRIC) => match regs[0] {
            0 => 1,
            1 | 5 | 6 => 0,
            2 => crate::ram::free() as u64,
            3 => kernel::hal::ram_bytes() as u64,
            4 => crate::intr_count::arch_timer_interrupt_count(),
            _ => u64::MAX,
        },
        (native::GATE, sysno::SPAWN_WAIT) => spawn_wait(ctx, regs),
        (native::GATE, sysno::RAMFS_CHDIR | sysno::RAMFS_READ) => fs_call(ctx, regs),
        _ => native::ENOSYS,
    };
    0
}

unsafe fn install(root: u64) {
    unsafe {
        asm!("dsb ishst","msr ttbr0_el1, {}","isb","tlbi vmalle1","dsb ish","isb",in(reg) root,options(nostack));
    }
}

// argv and env are separate NUL-delimited 256-byte blocks. No user pointer
// survives the switch. A child cannot recursively consume another slot.
fn spawn_wait(ctx: &Context<'_>, regs: &[u64; 20]) -> u64 {
    if !ctx.child {
        return (-11i64) as u64;
    };
    let mut path = [0u8; 256];
    let mut args = [0u8; 256];
    let mut env = [0u8; 256];
    let len = match copy_in(ctx.slot, regs[0], regs[1], &mut path) {
        Ok(n) => n,
        Err(e) => return e,
    };
    if copy_in(ctx.slot, regs[2], 256, &mut args).is_err()
        || copy_in(ctx.slot, regs[3], 256, &mut env).is_err()
    {
        return (-14i64) as u64;
    }
    if args[255] != 0 || env[255] != 0 || args[0] == 0 {
        return (-22i64) as u64;
    }
    let Ok(image) = ctx.fs.read_at(ctx.cwd.get(), &path[..len]) else {
        return (-2i64) as u64;
    };
    // The bootstrap endpoint is not a command, even through relative aliases.
    if ctx.server.is_some() && ctx.fs.read(b"/sbin/vfsd").is_ok_and(|s| ptr::eq(s, image)) {
        return (-2i64) as u64;
    }
    let (space, entry) = match Space::load(image, &args, &env, 0) {
        Ok(pair) => pair,
        Err(e) => return e as u64,
    };
    let identity = if let Some(s) = ctx.server {
        let id = s.next.get();
        let Some(next) = id.checked_add(1) else {
            return (-11i64) as u64;
        };
        s.next.set(next);
        id
    } else {
        3
    };
    let child = Context {
        server: ctx.server,
        identity,
        console_tool: console_tool(ctx.fs, image),
        can_manage_bare: ctx.server.is_some()
            && ctx
                .fs
                .read(b"/bin/barectl")
                .is_ok_and(|bin| ptr::eq(bin, image)),
        reply: Cell::new(None),
        fs: ctx.fs,
        slot: space.0,
        child: false,
        cwd: ctx.cwd.clone(),
        sdk_path: ctx.sdk_path.clone(),
    };
    unsafe { launch(&child, entry, ctx.slot.root) }
}

unsafe fn launch(ctx: &Context<'_>, entry: u64, restore: u64) -> u64 {
    unsafe {
        install(ctx.slot.root);
        let status = enter_init(entry, SP, ptr::from_ref(ctx).cast());
        install(restore);
        match status {
            1 => 0,
            2 => 139,
            _ => 1,
        }
    }
}

/// # Safety
/// Only once on CPU0 with interrupts masked, before scheduler initialization.
pub unsafe fn run(image: &[u8], fs: &RamFs<'_>, name: &[u8]) {
    #[cfg(feature = "smp")]
    let pinned = crate::secondary::pinned_pages();
    #[cfg(not(feature = "smp"))]
    let pinned = 0;
    let before = crate::ram::free() + pinned;
    let mut args = [0; 256];
    args[..name.len()].copy_from_slice(name);
    let mut env = [0; 256];
    let defaults = b"PATH=/bin\0";
    env[..defaults.len()].copy_from_slice(defaults);
    let Ok((space, entry)) = Space::load(image, &args, &env, 0) else {
        uart::puts("el0: image rejected or out of memory\n");
        return;
    };
    let server = if name == b"bsh" {
        let Some(s) = server::Server::start(fs) else {
            uart::puts("vfsd: startup failed\n");
            return;
        };
        Some(s)
    } else {
        None
    };
    let ctx = Context {
        server: server.as_ref(),
        identity: 1,
        console_tool: b"",
        can_manage_bare: false,
        reply: Cell::new(None),
        fs,
        slot: space.0,
        child: true,
        cwd: Cell::default(),
        sdk_path: Cell::new([0; 256]),
    };
    #[cfg(feature = "smp")]
    let unified =
        crate::primary::dynamic::console::ENABLE.load(core::sync::atomic::Ordering::Acquire) != 0;
    #[cfg(feature = "smp")]
    if unified {
        crate::primary::release_jobs();
        if crate::primary::dynamic::console::rpc(1) != 0 {
            uart::puts("unified: service startup failed; recovery shell\n");
        }
    }
    let status = unsafe { launch(&ctx, entry, mmu::default_kernel_ttbr0()) };
    #[cfg(feature = "smp")]
    if unified && !crate::primary::dynamic::console::finish() {
        uart::puts("unified: incomplete shutdown\n");
        return;
    }
    #[cfg(feature = "smp")]
    let before = if unified {
        crate::ram::initial()
    } else {
        before
    };
    drop(space);
    drop(server);
    #[cfg(feature = "smp")]
    let pinned = crate::secondary::pinned_pages();
    assert_eq!(crate::ram::free() + pinned, before);
    uart::puts(match status {
        0 => "el0: init exit 0\n",
        139 => "el0: fault contained\n",
        _ => "el0: init failed\n",
    });
}

#[cfg(feature = "smp")]
mod jobs {
    use super::*;
    use core::sync::atomic::{
        AtomicU64,
        Ordering::{Acquire, Release},
    };
    use kernel::memory::UserMap;
    const JOBS: usize = kernel::runqueue::N;
    const HEAP_BASE: u64 = kernel::STACK_TOP + PAGE as u64;
    // Dynamic siblings serialize heap operations and copies under transaction().
    // Leader teardown follows drain. Static jobs remain single-threaded.
    static mut MAPS: [UserMap; JOBS] = [const { UserMap::new() }; JOBS];
    static HEAPS: [AtomicU64; JOBS] = [const { AtomicU64::new(0) }; JOBS];
    const EXT: u64 = kernel::STACK_TOP + 4 * PAGE as u64;
    const N: usize = 512 - 4;
    #[derive(Clone, Copy)]
    struct Run {
        pa: usize,
        bytes: usize,
    }
    const EMPTY: Run = Run { pa: 0, bytes: 0 };
    static mut RUNS: [[Run; N]; JOBS] = [[EMPTY; N]; JOBS];
    fn flush(i: usize) {
        let tag = ((i + 1) as u64) << 48;
        unsafe {
            asm!("dsb ishst","tlbi aside1is, {}","dsb ish","isb",in(reg)tag,options(nostack));
        }
    }
    fn grow(i: usize, size: usize) -> u64 {
        let n = size.div_ceil(PAGE);
        if n == 0 || n > N {
            return 0;
        }
        let runs = unsafe { &mut *ptr::addr_of_mut!(RUNS[i]) };
        let (mut at, mut gap) = (0, 0);
        while at < N {
            if runs[at].bytes != 0 {
                gap = 0;
                at += runs[at].bytes.div_ceil(PAGE);
                continue;
            }
            gap += 1;
            at += 1;
            if gap == n {
                let first = at - n;
                let Some(pa) = crate::ram::take(n) else {
                    return 0;
                };
                unsafe {
                    (pa as *mut u8).write_bytes(0, n * PAGE);
                    aspace::heap_run(ROOTS[i].load(Acquire), 4 + first, n, Some(pa as u64));
                }
                runs[first] = Run { pa, bytes: size };
                flush(i);
                return EXT + (first * PAGE) as u64;
            }
        }
        0
    }
    fn shrink(i: usize, k: usize) -> bool {
        if k >= N {
            return false;
        }
        let entry = unsafe { &mut *ptr::addr_of_mut!(RUNS[i][k]) };
        let n = entry.bytes.div_ceil(PAGE);
        if n == 0 {
            return false;
        }
        unsafe {
            aspace::heap_run(ROOTS[i].load(Acquire), 4 + k, n, None);
            flush(i);
            crate::ram::give(entry.pa, n);
        }
        *entry = EMPTY;
        true
    }
    #[deny(unreachable_patterns)]
    pub fn heap_call(i: usize, op: u64, arg: u64, align: u64) -> u64 {
        let map = unsafe { &mut *ptr::addr_of_mut!(MAPS[i]) };
        let base = HEAPS[i].load(Acquire);
        if base == 0 {
            return 0;
        }
        match op {
            sysno::HEAP_ALLOC if arg != 0 && align.is_power_of_two() && align <= PAGE as u64 => {
                match map.reserve(arg as usize, align as usize) {
                    None => grow(i, arg as usize),
                    Some(off) => {
                        unsafe { (base as *mut u8).add(off).write_bytes(0, arg as usize) };
                        HEAP_BASE + off as u64
                    }
                }
            }
            sysno::HEAP_FREE if arg >= EXT => {
                u64::from(arg % 4096 == 0 && shrink(i, ((arg - EXT) / 4096) as usize))
            }
            sysno::HEAP_FREE => u64::from(
                arg.checked_sub(HEAP_BASE)
                    .is_some_and(|off| map.release(off as usize)),
            ),
            sysno::HEAP_FREE_BYTES => map.free_bytes() as u64,
            sysno::HEAP_GROWTH_BYTES => {
                let runs = unsafe { &*ptr::addr_of!(RUNS[i]) };
                let used: usize = runs.iter().map(|r| r.bytes.div_ceil(PAGE)).sum();
                ((N - used).min(crate::ram::free()) * PAGE) as u64
            }
            _ => 0,
        }
    }
    fn heap_buffer(i: usize, va: u64, n: usize) -> Option<*mut u8> {
        if va >= BASE + (2 << 21) {
            let end = va.checked_add(n.checked_sub(1)? as u64)?;
            if va >> 21 != end >> 21 {
                return None;
            }
            let root = ROOTS[i].load(Acquire);
            let first = unsafe { aspace::job_leaf(root, va)? };
            unsafe { aspace::job_leaf(root, end)? };
            return Some(((first & 0xffff_f000) + (va & 4095)) as *mut u8);
        }
        if va >= EXT {
            let offset = (va - EXT) as usize;
            if offset >= N * PAGE {
                return None;
            }
            let runs = unsafe { &*ptr::addr_of!(RUNS[i]) };
            let k = (0..=offset / PAGE).rev().find(|&k| runs[k].bytes != 0)?;
            let off = offset - k * PAGE;
            return (off.checked_add(n)? <= runs[k].bytes).then(|| (runs[k].pa + off) as *mut u8);
        }
        let off = va.checked_sub(HEAP_BASE)? as usize;
        let map = unsafe { &*ptr::addr_of!(MAPS[i]) };
        let base = HEAPS[i].load(Acquire);
        (base != 0 && map.contains(off, n)).then(|| (base as *mut u8).wrapping_add(off))
    }
    static ROOTS: [AtomicU64; JOBS] = [const { AtomicU64::new(0) }; JOBS];
    // Published by CPU0 before SMP release, then exclusively owned by the
    // pinned runner. No frame or root is retained in a dormant child.
    static mut PENDING: [Option<(Space, u64)>; JOBS] = [const { None }; JOBS];
    pub unsafe fn prepare_job(i: usize, image: &[u8], args: &[u8; 256], minimum: usize) {
        let loaded = Space::load(image, args, &[0; 256], minimum).ok();
        unsafe { ptr::addr_of_mut!(PENDING[i]).write(loaded) }
    }
    // Dynamic transaction held; caller checked SHM cleanup has not started.
    pub unsafe fn inspect_root(i: usize) -> Option<u64> {
        if HEAPS[i].load(Acquire) == 0 {
            return None;
        }
        Some(ROOTS[i].load(Acquire))
    }
    // Same transaction as inspect_root, after successful publication check.
    pub unsafe fn inspect_heap(i: usize) -> (u64, u64) {
        let map = unsafe { &*ptr::addr_of!(MAPS[i]) };
        let runs = unsafe { &*ptr::addr_of!(RUNS[i]) };
        (
            map.free_bytes() as u64,
            runs.iter().map(|r| r.bytes.div_ceil(PAGE) as u64).sum(),
        )
    }
    fn job_slot(i: usize) -> Slot {
        Slot {
            root: ROOTS[i].load(Acquire),
        }
    }
    #[cfg(board = "rpi4")]
    pub fn frame_io(i: usize, addr: u64, data: &mut [u8], out: bool) -> Option<()> {
        if data.len() > 1514 {
            return None;
        }
        unsafe { job_slot(i).copy_private(addr, data.as_mut_ptr(), data.len(), out) }
    }
    pub fn job_input(i: usize, addr: u64, len: u64, p: &mut kernel::mail::Packet) -> bool {
        if len <= 256
            && let Some(src) = heap_buffer(i, addr, len as usize)
        {
            unsafe { ptr::copy_nonoverlapping(src, p.data.as_mut_ptr(), len as usize) };
            p.len = len as u16;
            return true;
        }
        let Ok(n) = copy_in(job_slot(i), addr, len, &mut p.data) else {
            return false;
        };
        p.len = n as u16;
        true
    }
    pub fn job_output(i: usize, addr: u64, len: u64, p: &kernel::mail::Packet) -> bool {
        if len >= u64::from(p.len)
            && let Some(dst) = heap_buffer(i, addr, p.len as usize)
        {
            unsafe { ptr::copy_nonoverlapping(p.data.as_ptr(), dst, p.len as usize) };
            return true;
        }
        copy_out(job_slot(i), addr, len, &p.data[..p.len as usize]).is_ok()
    }
    pub fn job_write(i: usize, addr: u64, len: u64) -> u64 {
        let slot = job_slot(i);
        // Never spin on another CPU in the exception path.
        static CONSOLE: AtomicU64 = AtomicU64::new(0);
        if CONSOLE.compare_exchange(0, 1, Acquire, Acquire).is_err() {
            return (-11i64) as u64;
        }
        let result = if len <= 256
            && let Some(src) = heap_buffer(i, addr, len as usize)
        {
            for k in 0..len as usize {
                uart::putb(unsafe { src.add(k).read_volatile() });
            }
            len
        } else {
            write(slot, addr, len)
        };
        CONSOLE.store(0, Release);
        result
    }
    pub unsafe fn thread_enter(pc: u64, sp: u64, tagged: u64) -> u64 {
        unsafe {
            asm!("msr daifset,#0xf","dsb ish","ic iallu","dsb ish","msr ttbr0_el1, {}","isb",in(reg)tagged);
            let result = if crate::primary::dynamic::stopping(crate::primary::dynamic::current()) {
                4
            } else {
                enter_init(pc, sp, ptr::null())
            };
            asm!("msr daifset,#0xf","msr ttbr0_el1, {}","isb",in(reg)mmu::default_kernel_ttbr0());
            crate::primary::dynamic::set_root(0);
            result
        }
    }
    pub unsafe fn run_job(i: usize) -> u64 {
        let Some((space, entry)) = (unsafe { ptr::addr_of!(PENDING[i]).read() }) else {
            return 5;
        };
        unsafe { ptr::addr_of_mut!(PENDING[i]).write(None) }
        let root = space.0.root;
        let Some(frame) = crate::heap::RAM.frame() else {
            return 5;
        };
        let pa = frame.address() as u64;
        let saved: u64;
        unsafe {
            asm!("mrs {}, daif","msr daifset,#0xf","ic iallu","dsb ish","isb",out(reg)saved);
            ROOTS[i].store(root, Release);
            aspace::heap_leaf(root, Some(pa));
            HEAPS[i].store(pa, Release);
            // TCR.AS=0: eight ASID bits. Zero remains the untagged kernel/shell.
            let tag = ((i + 1) as u64) << 48;
            let tagged = root | tag;
            if crate::primary::dynamic::active() {
                crate::primary::dynamic::set_root(tagged)
            } else {
                crate::sched::current_root(tagged)
            }
            asm!("dsb ishst","msr ttbr0_el1, {}","isb",in(reg)tagged,options(nostack));
            let result = if if crate::primary::dynamic::active() {
                crate::primary::dynamic::stopping(i)
            } else {
                crate::primary::process::stopping(i)
            } {
                4
            } else {
                enter_init(entry, SP, ptr::null())
            };
            if crate::primary::dynamic::active() {
                crate::primary::dynamic::drain(i);
                crate::primary::dynamic::release_shm(i);
                crate::primary::dynamic::set_root(0)
            } else {
                crate::sched::current_root(0)
            }
            for k in 0..N {
                shrink(i, k);
            }
            HEAPS[i].store(0, Release);
            aspace::heap_leaf(root, None);
            // Switch away before invalidating; publish exit only after all
            // inner-shareable PEs have completed the ASID invalidation.
            asm!("dsb ishst","msr ttbr0_el1, {root}","isb","tlbi aside1is, {tag}","dsb ish","isb",root=in(reg)mmu::default_kernel_ttbr0(),tag=in(reg)tag,options(nostack));
            ptr::addr_of_mut!(MAPS[i]).write(UserMap::new());
            ROOTS[i].store(0, Release);
            drop(frame);
            drop(space);
            asm!("msr daif, {}",in(reg)saved);
            result
        }
    }
}
#[cfg(feature = "smp")]
pub use jobs::*;
