//! PID-bound SHM capabilities. All table changes and page walks below
//! are serialized with process publication, IPC and teardown. No remote
//! TCB access: an installed mapping pins its recorded root until cleanup.
use super::*;
use kernel::bsp::aspace;
const COUNT: usize = 16;
#[derive(Clone, Copy)]
struct Grant {
    pid: u64,
    handle: u64,
    writable: bool,
    root: u64,
    l3: usize,
}
const EMPTY_GRANT: Grant = Grant {
    pid: NONE,
    handle: 0,
    writable: false,
    root: 0,
    l3: 0,
};
struct Object {
    owner: u64,
    pa: usize,
    pages: usize,
    grants: [Grant; N],
    generation: u64,
}
impl Object {
    const fn new() -> Self {
        Self {
            owner: NONE,
            pa: 0,
            pages: 0,
            grants: [EMPTY_GRANT; N],
            generation: 0,
        }
    }
    fn issue(&mut self, slot: usize, pid: u64, writable: bool) -> Result<u64, u64> {
        let g = &mut self.grants[index(pid)];
        if g.pid != NONE {
            return Err(2);
        }
        let seq = self.generation.checked_add(COUNT as u64).ok_or(2u64)?;
        self.generation = seq;
        *g = Grant {
            pid,
            handle: seq | slot as u64,
            writable,
            ..EMPTY_GRANT
        };
        Ok(g.handle)
    }
    fn unmap(&mut self, slot: usize, j: usize) {
        let g = &mut self.grants[j];
        if g.l3 != 0 {
            unsafe {
                aspace::shared_remove(g.root, slot, j + 1);
                ram::give(g.l3, 1)
            }
            bpoll::notify(j);
            g.l3 = 0;
            g.root = 0;
        }
    }
    fn remove(&mut self, slot: usize, j: usize) {
        self.unmap(slot, j);
        self.grants[j] = EMPTY_GRANT;
    }
    fn destroy(&mut self, slot: usize) {
        for j in 0..N {
            self.remove(slot, j)
        }
        #[cfg(board = "qemu_virt")]
        let reclaim = !virtio::quarantined(self.pa) && !usb::quarantined(self.pa);
        #[cfg(not(board = "qemu_virt"))]
        let reclaim = !usb::quarantined(self.pa);
        if reclaim {
            unsafe { ram::give(self.pa, self.pages) }
        }
        self.pa = 0;
        self.pages = 0;
        self.owner = NONE;
    }
}
static mut TABLE: [Object; COUNT] = [const { Object::new() }; COUNT];
pub(super) fn closed(pid: u64) -> bool {
    CLOSED[index(pid)].load(Acquire) == pid
}
// SAFETY: the unique transaction guard serializes access for this borrow.
fn objects(_lock: &mut Guard) -> &mut [Object; COUNT] {
    unsafe { &mut *ptr::addr_of_mut!(TABLE) }
}
static CLOSED: [A; N] = [const { A::new(NONE) }; N];
// Called before the leader drops its page tables; also covers LOAD_FAILED.
// A concurrent grant to a dying leader must not survive its cleanup pass.
pub(super) fn cleanup(i: usize) {
    let mut lock = transaction();
    let pid = DIR[i].pid.load(Acquire);
    CLOSED[i].store(pid, Release);
    super::bare_client::cleanup(i, &mut lock);
    for (slot, o) in objects(&mut lock).iter_mut().enumerate() {
        if o.owner == pid {
            o.destroy(slot)
        } else if o.grants[i].pid == pid {
            o.remove(slot, i)
        }
    }
}
#[deny(unreachable_patterns)]
pub(super) fn call(i: usize, op: u64, a: u64, b: u64, c: u64) -> Result<u64, u64> {
    if !leader(i) {
        return Err(8);
    }
    let pid = DIR[i].pid.load(Acquire);
    if op == super::sysno::SHM_CREATE {
        if !(1..=512).contains(&a) {
            return Err(3);
        }
        let pages = a as usize;
        // Don't stall other CPUs on transaction() while clearing a large run.
        let pa = ram::take(pages).ok_or(12u64)?;
        unsafe { ptr::write_bytes(pa as *mut u8, 0, pages * 4096) }
        let mut lock = transaction();
        for (slot, o) in objects(&mut lock).iter_mut().enumerate() {
            if o.owner == NONE
                && let Ok(handle) = o.issue(slot, pid, true)
            {
                o.owner = pid;
                o.pa = pa;
                o.pages = pages;
                return Ok(handle);
            }
        }
        unsafe { ram::give(pa, pages) }
        return Err(2);
    }
    let mut lock = transaction();
    let slot = a as usize & (COUNT - 1);
    let o = &mut objects(&mut lock)[slot];
    let g = o.grants[i];
    if g.pid != pid || g.handle != a {
        return Err(8);
    }
    #[cfg(board = "qemu_virt")]
    if matches!(op, super::sysno::SHM_UNMAP | super::sysno::SHM_CLOSE) && virtio::pinned(a) {
        return Err(2);
    }
    #[cfg(board = "qemu_virt")]
    if matches!(op, super::sysno::SHM_GRANT | super::sysno::SHM_SEND) && virtio::private_ring(a) {
        return Err(8);
    }
    match op {
        super::sysno::SHM_GRANT | super::sysno::SHM_SEND if o.owner == pid => {
            if c > 1 {
                return Err(3);
            }
            let j = channel(i, b)?;
            if !leader(j) || CLOSED[j].load(Acquire) == b {
                return Err(3);
            }
            if op == super::sysno::SHM_GRANT {
                return o.issue(slot, b, c == 1);
            }
            if BOXES[i][j].ready() {
                return Err(2);
            }
            let token = o.issue(slot, b, c == 1)?;
            let mut packet = Packet::EMPTY;
            packet.len = 8;
            packet.data[..8].copy_from_slice(&token.to_le_bytes());
            if BOXES[i][j].send(&packet).is_err() {
                o.remove(slot, j);
                return Err(2);
            }
            poke(j);
            Ok(0)
        }
        super::sysno::SHM_MAP => {
            if b > 1 {
                return Err(3);
            }
            if b == 1 && !g.writable {
                return Err(8);
            }
            if g.l3 != 0 {
                return Err(2);
            }
            let root = unsafe { (*tcb(i)).root & 0xffff_ffff };
            let l3 = ram::take(1).ok_or(12u64)?;
            let va = unsafe {
                ptr::write_bytes(l3 as *mut u8, 0, 4096);
                let dma = cfg!(board = "rpi4")
                    && driver::device(pid) == Some(kernel::driver_policy::USB)
                    && o.pages == kernel::driver_policy::USB_POOL_PAGES
                    && o.owner == pid;
                if dma {
                    for p in (o.pa..o.pa + o.pages * 4096).step_by(64) {
                        asm!("dc civac, {}",in(reg)p,options(nostack))
                    }
                    asm!("dsb sy", options(nostack));
                }
                aspace::shared_install(root, slot, l3, o.pa, o.pages, b == 1, dma)
            };
            o.grants[i].l3 = l3;
            o.grants[i].root = root;
            Ok(va)
        }
        super::sysno::SHM_UNMAP if g.l3 != 0 => {
            o.unmap(slot, i);
            Ok(0)
        }
        super::sysno::SHM_UNMAP => Err(3),
        super::sysno::SHM_REVOKE if o.owner == pid => {
            let j = index(b);
            if b == NONE || b == pid || o.grants[j].pid != b {
                return Err(3);
            }
            o.remove(slot, j);
            Ok(0)
        }
        super::sysno::SHM_CLOSE => {
            if o.owner == pid {
                o.destroy(slot)
            } else {
                o.remove(slot, i)
            }
            Ok(0)
        }
        super::sysno::SHM_PAGES => Ok(o.pages as u64),
        _ => Err(8),
    }
}

pub(super) fn usage(lock: &mut Guard) -> (u64, u64) {
    objects(lock)
        .iter()
        .filter(|o| o.owner != NONE)
        .fold((0, 0), |(n, p), o| (n + 1, p + o.pages as u64))
}
pub(super) fn process_usage(lock: &mut Guard, pid: u64) -> (u64, u64) {
    objects(lock)
        .iter()
        .filter(|o| o.grants[index(pid)].pid == pid)
        .fold((0, 0), |(n, p), o| {
            (
                n + 1,
                p + if o.grants[index(pid)].l3 != 0 {
                    o.pages as u64
                } else {
                    0
                },
            )
        })
}

// Only a mapped owner's own full-generation handle may be pinned. Device
// ring memory must be private; its descriptor table remains kernel-only.
pub(super) fn dma_owner(
    g: &mut Guard,
    pid: u64,
    token: u64,
    pages: usize,
    private: bool,
) -> Result<usize, u64> {
    let obj = &objects(g)[token as usize & (COUNT - 1)];
    let grant = obj.grants[index(pid)];
    if obj.owner != pid
        || grant.pid != pid
        || grant.handle != token
        || grant.l3 == 0
        || obj.pages != pages
    {
        return Err(8);
    }
    if private && obj.grants.iter().any(|g| g.pid != NONE && g.pid != pid) {
        return Err(8);
    }
    Ok(obj.pa)
}

// Called only by bpoll with transaction held. Fixed offsets, no user pointers.
// Match the grant generation and the binding generation, not just the port.
fn network_page(i: usize, h: u64) -> Option<usize> {
    let o = unsafe { &(*ptr::addr_of!(TABLE))[h as usize & (COUNT - 1)] };
    let g = o.grants[i];
    if g.pid != DIR[i].pid.load(Acquire)
        || g.handle != h
        || g.l3 == 0
        || o.pages != 129
        || !g.writable
        || !live(o.owner)
    {
        return None;
    }
    Some(o.pa)
}
pub(super) fn tcp_level(i: usize, h: u64, id: u64) -> Option<u64> {
    let pa = network_page(i, h)?;
    let v = unsafe { (&*(pa as *const A).add(264 + (id as usize & 7))).load(Acquire) };
    (id != 0 && v >> 4 == id).then_some(v & 15)
}
pub(super) fn udp_level(i: usize, h: u64, lane: u64) -> Option<u64> {
    let pa = network_page(i, h)?;
    let word = |k: usize| unsafe { (&*(pa as *const A).add(k)).load(Acquire) };
    let base = 512 + (lane as usize & 63) * 1024;
    if word(base + 193) == 0 || word(base + 196) != lane >> 6 {
        return None;
    }
    Some(
        u64::from(word(base + (word(base + 194) as usize % 4) * 256) != 0)
            | 2 * u64::from(word(0) == 0),
    )
}
