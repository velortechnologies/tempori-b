#![allow(dead_code)]
//! Local EL0 prototype. No dependency on a published SDK.
#[path = "../abi/syscalls.rs"]
mod sysno;
use core::arch::asm;
use sysno::{Selector, boot};
fn call(op: Selector, mut x0: u64, x1: u64, x2: u64, x3: u64, x4: u64) -> i64 {
    unsafe {
        asm!("svc #26",in("x8") op as u64,inlateout("x0") x0,inlateout("x1") x1=>_,in("x2") x2,in("x3") x3,in("x4") x4);
    }
    x0 as i64
}
fn call_boot(op: boot::Selector, mut x0: u64, x1: u64, x2: u64, x3: u64, x4: u64) -> i64 {
    unsafe {
        asm!("svc #26",in("x8") op as u64,inlateout("x0") x0,inlateout("x1") x1=>_,in("x2") x2,in("x3") x3,in("x4") x4);
    }
    x0 as i64
}
pub fn write(bytes: &[u8]) {
    for chunk in bytes.chunks(256) {
        if call(
            Selector::WRITE,
            chunk.as_ptr() as u64,
            chunk.len() as u64,
            0,
            0,
            0,
        ) != chunk.len() as i64
        {
            exit(2);
        }
    }
}
pub fn exit(status: u64) -> ! {
    call(Selector::EXIT, status, 0, 0, 0, 0);
    loop {
        core::hint::spin_loop();
    }
}
pub fn read_byte() -> u8 {
    call(Selector::READ_BYTE, 0, 0, 0, 0, 0) as u8
}
#[path = "bpoll.rs"]
pub mod bpoll;
#[path = "vfs.rs"]
pub mod vfs;
pub use vfs::{chdir, read_at, read_dir, spawn_wait};
pub fn raw_dir(path: &[u8], index: u64, out: &mut [u8]) -> i64 {
    call(
        Selector::RAMFS_READ_DIR,
        path.as_ptr() as u64,
        path.len() as u64,
        index,
        out.as_mut_ptr() as u64,
        out.len() as u64,
    )
}

// Native startup block at initial SP. Each vector ends with a zero byte.
#[repr(C)]
pub struct Start {
    pub args: [u8; 256],
    pub env: [u8; 256],
}
pub fn strings(block: &[u8; 256]) -> impl Iterator<Item = &[u8]> {
    block.split(|&b| b == 0).take_while(|s| !s.is_empty())
}
pub fn getenv<'a>(env: &'a [u8; 256], key: &[u8]) -> Option<&'a [u8]> {
    strings(env).find_map(|s| s.strip_prefix(key)?.strip_prefix(b"="))
}
fn raw_spawn(path: &[u8], args: &[u8; 256], env: &[u8; 256]) -> i64 {
    call(
        Selector::SPAWN_WAIT,
        path.as_ptr() as u64,
        path.len() as u64,
        args.as_ptr() as u64,
        env.as_ptr() as u64,
        0,
    )
}
pub fn raw_read(path: &[u8], offset: u64, out: &mut [u8]) -> i64 {
    call(
        Selector::RAMFS_READ,
        path.as_ptr() as u64,
        path.len() as u64,
        offset,
        out.as_mut_ptr() as u64,
        out.len() as u64,
    )
}

/// SVC 26 heap for scheduled EL0 tasks only. Opt in at the executable root:
/// `#[global_allocator] static HEAP: tempori::heap::Heap = tempori::heap::Heap;`
pub mod heap {
    use super::{Selector, call};
    use core::alloc::{GlobalAlloc, Layout};

    pub struct Heap;

    /// Available growth budget, not a contiguous allocation guarantee.
    pub fn growth_bytes() -> usize {
        call(Selector::HEAP_GROWTH_BYTES, 0, 0, 0, 0, 0) as usize
    }
    /// Aggregate free bytes in the original small allocation page.
    pub fn free_bytes() -> usize {
        call(Selector::HEAP_FREE_BYTES, 0, 0, 0, 0, 0) as usize
    }

    /// Returns null on invalid layout, unsupported alignment or exhaustion.
    pub fn allocate(size: usize, align: usize) -> *mut u8 {
        call(Selector::HEAP_ALLOC, size as u64, align as u64, 0, 0, 0) as *mut u8
    }

    /// # Safety
    /// If this address names a live allocation, own it exclusively and
    /// stop using it on success. A stale pointer can name a reused block.
    pub unsafe fn release(ptr: *mut u8) -> bool {
        call(Selector::HEAP_FREE, ptr as u64, 0, 0, 0, 0) == 1
    }

    // SAFETY: the scheduled ABI returns distinct aligned regions, or zero.
    // EL1 owns allocation lengths and accepts only exact live block bases.
    unsafe impl GlobalAlloc for Heap {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            allocate(layout.size(), layout.align())
        }
        unsafe fn dealloc(&self, ptr: *mut u8, _: Layout) {
            let _ = unsafe { release(ptr) };
        }
    }
}

/// Scheduled ABI. Passing a handle number alone never transfers authority.
pub mod caps {
    use super::Selector;
    use core::arch::asm;
    pub type Handle = u64;
    pub(super) fn invoke(op: Selector, mut a: u64, mut b: u64, c: u64) -> Result<u64, u64> {
        unsafe {
            asm!("svc #26",in("x8")op as u64,inlateout("x0")a,inlateout("x1")b,inlateout("x2")c=>_);
        }
        if b == 0 { Ok(a) } else { Err(b) }
    }
    pub fn task_id() -> u64 {
        super::call(Selector::TASK_ID, 0, 0, 0, 0, 0) as u64
    }
    pub fn issue(owner: u64, dst: u64, delegate: bool) -> Result<Handle, u64> {
        invoke(Selector::CAP_ISSUE, owner, dst, delegate as u64)
    }
    pub fn revoke(h: Handle) -> Result<(), u64> {
        invoke(Selector::CAP_REVOKE, h, 0, 0).map(|_| ())
    }
    pub fn send(h: Handle, word: u64) -> Result<(), u64> {
        invoke(Selector::CAP_SEND, h, word, 0).map(|_| ())
    }
    pub fn try_recv(src: u64) -> Result<u64, u64> {
        invoke(Selector::CAP_TRY_RECV, src, 0, 0)
    }
    pub fn copy_send(h: Handle, to: u64) -> Result<(), u64> {
        invoke(Selector::CAP_COPY_SEND, h, to, 0).map(|_| ())
    }
    /// Bootstrap channel: requires the corresponding static grant.
    pub fn control_send(peer: u64, word: u64) -> Result<(), u64> {
        invoke(Selector::TASK_SEND_WORD, word, peer, 0).map(|_| ())
    }
    pub fn control_recv(peer: u64) -> Result<u64, u64> {
        invoke(Selector::TASK_RECV_WORD, 0, peer, 0)
    }
}

/// Bounded process pools; absolute monotonic deadlines in nanoseconds.
pub mod process {
    use super::{Selector, caps::invoke};
    pub type Pid = u64;
    pub const FAULT: u64 = 1 << 32;
    pub const LOAD_FAILED: u64 = 3 << 32;
    pub const KILLED: u64 = 2 << 32;
    pub fn now() -> u64 {
        super::call(Selector::CLOCK_NS, 0, 0, 0, 0, 0) as u64
    }
    pub fn spawn_with_signal(path: &[u8], arg: u64, target: Pid) -> Result<Pid, u64> {
        launch(Selector::PROC_SPAWN_SIGNAL, path, arg, target)
    }
    /// Request a minimum stack in 4 KiB pages (1..=64).
    pub fn spawn_with_stack(path: &[u8], arg: u64, pages: u64) -> Result<Pid, u64> {
        launch(Selector::PROC_SPAWN_STACK, path, arg, pages)
    }
    fn launch(op: Selector, path: &[u8], arg: u64, target: u64) -> Result<Pid, u64> {
        let mut a = path.as_ptr() as u64;
        let mut b = path.len() as u64;
        unsafe {
            core::arch::asm!("svc #26",in("x8")op as u64,inlateout("x0")a,inlateout("x1")b,in("x2")arg,in("x3")target);
        }
        if b == 0 { Ok(a) } else { Err(b) }
    }
    pub fn spawn(path: &[u8], arg: u64) -> Result<Pid, u64> {
        spawn_with_signal(path, arg, 0)
    }
    pub fn kill(pid: Pid) -> Result<(), u64> {
        invoke(Selector::PROC_KILL, pid, 0, 0).map(|_| ())
    }
    pub fn wait(pid: Pid, end: u64) -> Result<u64, u64> {
        invoke(Selector::PROC_WAIT, pid, end, 0)
    }
    pub fn signal(pid: Pid, bits: u64) -> Result<(), u64> {
        invoke(Selector::PROC_SIGNAL, pid, bits, 0).map(|_| ())
    }
    pub fn wait_signal(mask: u64, end: u64) -> Result<u64, u64> {
        invoke(Selector::PROC_WAIT_SIGNAL, mask, end, 0)
    }
    pub fn poll_signal(mask: u64) -> Result<u64, u64> {
        wait_signal(mask, 0)
    }
    pub fn pid() -> Result<Pid, u64> {
        invoke(Selector::PROC_PID, 0, 0, 0)
    }
}

/// Read-only native process view, independent of the boot shell.
pub mod bird {
    use super::{
        Selector,
        caps::invoke,
        line::decimal,
        process::{Pid, pid},
    };
    pub fn authorize_issuer(p: Pid) -> Result<(), u64> {
        invoke(Selector::PROC_AUTHORIZE_ISSUER, p, 0, 0).map(|_| ())
    }
    pub fn entry(slot: u64) -> Result<Pid, u64> {
        invoke(Selector::PROC_ENTRY, slot, 0, 0)
    }
    pub fn info(p: Pid) -> Result<u64, u64> {
        invoke(Selector::PROC_INFO, p, 0, 0)
    }
    pub fn read(path: &[u8], out: &mut [u8]) -> Result<usize, u64> {
        let key = path
            .strip_prefix(b"/bird/proc/")
            .and_then(|v| v.strip_suffix(b"/status"))
            .ok_or(3u64)?;
        let p = if key == b"self" {
            pid()?
        } else {
            if key.is_empty() || key.len() > 20 || (key.len() > 1 && key[0] == b'0') {
                return Err(3);
            }
            let mut n = 0u64;
            for &d in key {
                if !d.is_ascii_digit() {
                    return Err(3);
                }
                n = n
                    .checked_mul(10)
                    .and_then(|v| v.checked_add((d - b'0') as u64))
                    .ok_or(3u64)?;
            }
            n
        };
        let v = info(p)?;
        let state: &[u8] = match v & 255 {
            1 => b"starting",
            2 => b"running",
            3 => b"stopping",
            4 => b"done",
            5 => b"cleaning",
            _ => return Err(3),
        };
        let mut a = [0; 20];
        let mut b = [0; 20];
        let mut n = 0;
        for part in [
            b"Pid: " as &[u8],
            decimal(p, &mut a),
            b"\nCPU: ",
            decimal(v >> 8, &mut b),
            b"\nState: ",
            state,
            b"\n",
        ] {
            let end = n + part.len();
            out.get_mut(n..end).ok_or(5u64)?.copy_from_slice(part);
            n = end;
        }
        Ok(n)
    }
}

/// Dynamic supervisor profile. All time values are monotonic ns.
pub mod dynamic {
    use super::{Selector, caps::invoke, process::Pid};
    #[derive(Clone, Copy)]
    pub enum Policy {
        Fifo,
        RoundRobin,
        Edf(u32),
    }
    #[derive(Clone, Copy)]
    pub struct Launch {
        pub cpu: u8,
        pub priority: u8,
        pub policy: Policy,
        pub held: bool,
        pub peer: Option<Pid>,
    }
    impl Launch {
        /// A service that waits for its grants: FIFO, priority 12, no peer.
        pub fn held(cpu: u8) -> Self {
            Self {
                cpu,
                priority: 12,
                policy: Policy::Fifo,
                held: true,
                peer: None,
            }
        }
        pub fn spawn(self, path: &[u8], arg: u64) -> Result<Pid, u64> {
            let kind = match self.policy {
                Policy::Fifo => 0,
                Policy::RoundRobin => 1,
                Policy::Edf(ns) => 2 | ((ns as u64) << 16),
            };
            let config = self.cpu as u64
                | (self.priority as u64) << 8
                | kind << 16
                | (self.held as u64) << 24;
            let mut a = path.as_ptr() as u64;
            let mut b = path.len() as u64;
            unsafe {
                core::arch::asm!("svc #26",in("x8")Selector::PROC_SPAWN as u64,inlateout("x0")a,inlateout("x1")b,in("x2")arg,in("x3")config,in("x4")self.peer.unwrap_or(u64::MAX));
            }
            if b == 0 { Ok(a) } else { Err(b) }
        }
    }
    /// Supervisor only. Bind an unbound process to a generation-checked peer.
    pub fn connect(client: Pid, server: Pid) -> Result<(), u64> {
        invoke(Selector::PROC_CONNECT, client, server, 0).map(|_| ())
    }
    pub fn resume(p: Pid) -> Result<u64, u64> {
        invoke(Selector::PROC_RESUME, p, 0, 0)
    }
    pub fn send(p: Pid, v: u64) -> Result<u64, u64> {
        invoke(Selector::PROC_SEND, p, v, 0)
    }
    pub fn recv(p: Pid, deadline: u64) -> Result<u64, u64> {
        invoke(Selector::PROC_RECV, p, deadline, 0)
    }
    pub const FIRST: u64 = 1;
    pub const SECOND: u64 = 2;
    pub const SIGNAL: u64 = 4;
    pub const INTERRUPT: u64 = 8;
    pub const CLOSED: u64 = 48;
    #[derive(Clone, Copy)]
    #[repr(u64)]
    pub enum Interrupt {
        None = 0,
        Virtio = 1,
        Uart = 2,
        Gpio = 3,
        I2c = 4,
        Genet = 5,
        /// Controller line of the `Usb0` lease. Readiness is level-triggered until
        /// [`UsbHost::ack`](super::driver::UsbHost::ack).
        Usb = 6,
    }
    pub fn wait_any(
        peers: [Option<Pid>; 2],
        signals: u64,
        irq: Interrupt,
        deadline: u64,
    ) -> Result<u64, u64> {
        let mut a = peers[0].unwrap_or(u64::MAX);
        let mut b = peers[1].unwrap_or(u64::MAX);
        unsafe {
            core::arch::asm!("svc #26",in("x8")Selector::WAIT_ANY as u64,inlateout("x0")a,inlateout("x1")b,in("x2")signals,in("x3")irq as u64,in("x4")deadline);
        }
        if b == 0 { Ok(a) } else { Err(b) }
    }
    pub fn yield_cpu() {
        invoke(Selector::SCHED_YIELD, 0, 0, 0).unwrap();
    }
    pub fn sleep_until(t: u64) {
        invoke(Selector::SCHED_SLEEP_UNTIL, t, 0, 0).unwrap();
    }
    pub fn send_until(p: Pid, value: u64, deadline: u64) -> Result<u64, u64> {
        invoke(Selector::PROC_SEND_UNTIL, p, value, deadline)
    }
    pub fn timer_irqs() -> u64 {
        invoke(Selector::SCHED_TIMER_IRQS, 0, 0, 0).unwrap()
    }
    pub fn grant_kill(holder: Pid, target: Option<Pid>) -> Result<u64, u64> {
        invoke(
            Selector::PROC_GRANT_KILL,
            holder,
            target.unwrap_or(u64::MAX),
            0,
        )
    }
    pub fn preemptions() -> u64 {
        invoke(Selector::SCHED_PREEMPTIONS, 0, 0, 0).unwrap()
    }
    pub fn priority() -> u64 {
        invoke(Selector::TASK_PRIORITY, 0, 0, 0).unwrap()
    }
}

#[path = "thread.rs"]
pub mod thread;

#[path = "shm.rs"]
pub mod shm;

#[path = "inspect.rs"]
pub mod inspect;

#[path = "driver.rs"]
pub mod driver;

#[path = "link.rs"]
pub mod link;

pub mod line;
#[path = "virtio.rs"]
pub mod virtio;

#[path = "socket.rs"]
pub mod socket;
#[path = "tcp.rs"]
pub mod tcp;

#[path = "bare.rs"]
pub mod bare;

pub mod bootctl {
    use super::{Selector, boot, caps::invoke};
    pub fn request(cmd: u64) -> i64 {
        super::call_boot(boot::Selector::CONSOLE_REQUEST, cmd, 0, 0, 0, 0)
    }
    /// Waits for a shell request or a child exit (high bit set, then the pid).
    pub fn next() -> Result<u64, u64> {
        next_until(u64::MAX)
    }
    /// The same with a deadline: error 6 when it expires. 0 does not wait.
    ///
    /// The shell can withdraw its request at any time. A bpoll loop must use 0, because the
    /// request can be gone after the event of [`Fd::console`](super::bpoll::Fd::console).
    pub fn next_until(deadline: u64) -> Result<u64, u64> {
        invoke(Selector::CONSOLE_NEXT, deadline, 0, 0)
    }
    pub fn reply(value: u64) -> Result<u64, u64> {
        invoke(Selector::CONSOLE_REPLY, value, 0, 0)
    }
}

#[path = "header.rs"]
pub mod header;

#[path = "block.rs"]
pub mod block;
#[path = "blockdev.rs"]
pub mod blockdev;
#[path = "devfs.rs"]
pub mod devfs;
#[path = "ethercat.rs"]
pub mod ethercat;

#[path = "net.rs"]
pub mod net;
