//! Fixed process tables. Serialize changes and scans with the IPC transaction;
//! do not keep a guard across a context switch or a userspace access fault.
use super::*;
const CAP: usize = 16;
const R: u64 = 1;
const W: u64 = 2;
const ERR: u64 = 4;
const HUP: u64 = 8;
type Res = Result<u64, u64>;
#[derive(Clone, Copy)]
enum Kind {
    Empty,
    Poll,
    Counter(u64),
    Timer(u64),
    Ipc(u64),
    Signals(u64),
    Irq(u64),
    Reader {
        writer: u64,
        data: Option<u64>,
    },
    Writer(u64),
    File(&'static [u8]),
    Directory(kernel::ramfs::Dir),
    Bare(usize),
    Tcp(u64, u64),
    Udp(u64, u64),
    /// Requests of the boot shell and child exits, the wake sources of `CONSOLE_NEXT`.
    Console,
}
#[derive(Clone, Copy)]
struct Entry {
    fd: u64,
    k: Kind,
    owner: u64,
}
#[derive(Clone, Copy, Default)]
struct Watch {
    poll: u64,
    fd: u64,
    token: u32,
    mask: u64,
}
struct Table {
    cursor: [usize; CAP],
    serial: u64,
    version: u64,
    entries: [Entry; CAP],
    watches: [Watch; CAP],
}
const EMPTY_ENTRY: Entry = Entry {
    fd: 0,
    k: Kind::Empty,
    owner: NONE,
};
const INIT: Table = Table {
    cursor: [0; CAP],
    serial: 0,
    version: 0,
    entries: [EMPTY_ENTRY; CAP],
    watches: [Watch {
        poll: 0,
        fd: 0,
        token: 0,
        mask: 0,
    }; CAP],
};
static mut TABLES: [Table; N] = [const { INIT }; N];
static WAITING: [A; N] = [const { A::new(0) }; N];
// Each task is the sole reader and writer of its own returned batch.
static BATCH: [[A; CAP]; N] = [const { [const { A::new(0) }; CAP] }; N];
fn table(g: usize, _guard: &mut Guard) -> &mut Table {
    unsafe { &mut (*ptr::addr_of_mut!(TABLES))[g] }
}
pub(super) fn notify(i: usize) {
    if WAITING[i].load(Acquire) != 0 {
        poke(i)
    }
}
fn wake(g: usize) {
    for j in 0..N {
        if WAITING[j].load(Acquire) != 0 && group(j) == g {
            poke(j)
        }
    }
}
pub(super) fn cleanup(i: usize) {
    let mut lock = transaction();
    WAITING[i].store(0, Release);
    for a in &BATCH[i] {
        a.store(0, Relaxed)
    }
    if leader(i) {
        let t = table(i, &mut lock);
        t.entries.fill(EMPTY_ENTRY);
        t.watches.fill(Watch::default());
    }
}
fn slot(fd: u64) -> usize {
    fd as usize & (CAP - 1)
}
impl Table {
    fn get(&self, fd: u64) -> Result<Entry, u64> {
        let e = self.entries[slot(fd)];
        if fd == 0 || e.fd != fd { Err(3) } else { Ok(e) }
    }
    fn add(&mut self, k: Kind, owner: u64) -> Res {
        let j = self.entries.iter().position(|e| e.fd == 0).ok_or(2u64)?;
        self.serial = self.serial.checked_add(CAP as u64).ok_or(2u64)?;
        let fd = self.serial | j as u64;
        self.cursor[j] = 0;
        self.entries[j] = Entry { fd, k, owner };
        Ok(fd)
    }
    fn close(&mut self, fd: u64) -> Res {
        self.get(fd)?;
        self.entries[slot(fd)] = EMPTY_ENTRY;
        for w in &mut self.watches {
            if w.poll == fd || w.fd == fd {
                *w = Watch::default()
            }
        }
        Ok(0)
    }
    fn ctl(&mut self, op: u64, p: u64, f: u64, arg: u64) -> Res {
        if !matches!(self.get(p)?.k, Kind::Poll) || matches!(self.get(f)?.k, Kind::Poll) {
            return Err(3);
        }
        let found = self.watches.iter().position(|w| w.poll == p && w.fd == f);
        let j = match (op, found) {
            (super::sysno::POLL_ADD, None) => {
                self.watches.iter().position(|w| w.poll == 0).ok_or(2u64)?
            }
            (super::sysno::POLL_ADD, Some(_)) => return Err(2),
            (_, Some(j)) => j,
            _ => return Err(3),
        };
        let mask = arg as u32 as u64;
        if op != super::sysno::POLL_DEL && !(1..=15).contains(&mask) {
            return Err(3);
        }
        self.watches[j] = if op == super::sysno::POLL_DEL {
            Watch::default()
        } else {
            Watch {
                poll: p,
                fd: f,
                token: (arg >> 32) as u32,
                mask,
            }
        };
        Ok(0)
    }
    fn level(&self, i: usize, e: Entry, ts: u64) -> u64 {
        if e.owner != NONE && e.owner != DIR[i].pid.load(Acquire) {
            return ERR;
        }
        match e.k {
            Kind::Empty | Kind::Poll => ERR,
            Kind::File(_) | Kind::Directory(_) => R,
            Kind::Counter(v) => u64::from(v != 0) * R | u64::from(v != NONE) * W,
            Kind::Timer(t) => u64::from(t != NONE && ts >= t) * R,
            Kind::Reader { writer, data } => {
                u64::from(data.is_some()) * R | u64::from(self.get(writer).is_err()) * HUP
            }
            Kind::Writer(r) => match self.get(r).map(|e| e.k) {
                Ok(Kind::Reader { data: None, .. }) => W,
                Ok(_) => 0,
                _ => ERR | HUP,
            },
            Kind::Ipc(p) => {
                let j = index(p);
                let mut m = 0;
                if DIR[j].pid.load(Acquire) == p && BOXES[j][i].ready() {
                    m |= R
                }
                if !live(p) {
                    m |= HUP
                } else if !BOXES[i][j].ready() {
                    m |= W
                }
                m
            }
            Kind::Signals(mask) => u64::from(DIR[i].signals.load(Acquire) & mask != 0),
            Kind::Irq(line) => {
                if irq_ok(i, line) {
                    u64::from(events(i, [NONE, NONE, 0, line]) & 8 != 0)
                } else {
                    ERR | HUP
                }
            }
            Kind::Bare(cpu) => bare_client::level(i, cpu).unwrap_or(ERR | HUP),
            Kind::Tcp(h, id) => shm::tcp_level(i, h, id).unwrap_or(ERR | HUP),
            Kind::Udp(h, lane) => shm::udp_level(i, h, lane).unwrap_or(ERR | HUP),
            Kind::Console => u64::from(console::ready()) * R,
        }
    }
    fn scan(
        &mut self,
        i: usize,
        p: u64,
        limit: usize,
        mut until: u64,
    ) -> Result<(usize, u64), u64> {
        if !matches!(self.get(p)?.k, Kind::Poll) {
            return Err(3);
        }
        let now = time::monotonic_ns();
        let mut n = 0;
        let start = self.cursor[slot(p)];
        for step in 0..CAP {
            let at = (start + step) % CAP;
            let w = self.watches[at];
            if w.poll != p {
                continue;
            }
            let e = self.get(w.fd)?;
            if let Kind::Timer(t) = e.k
                && w.mask & R != 0
            {
                until = until.min(t)
            }
            // An isolated bare CPU never issues a management interrupt. Sample only subscribed queues.
            if matches!(e.k, Kind::Bare(_)) {
                until = until.min(now.saturating_add(100_000))
            }
            let bits = self.level(i, e, now) & (w.mask | ERR | HUP);
            if bits != 0 {
                if limit == 0 {
                    return Ok((1, until));
                }
                BATCH[i][n].store((w.token as u64) << 32 | bits, Relaxed);
                n += 1;
                if n == limit {
                    self.cursor[slot(p)] = (at + 1) % CAP;
                    break;
                }
            }
        }
        Ok((n, until))
    }
}
/// Indicates whether some lease of this board covers interrupt `line`.
pub(super) fn irq_exists(line: u64) -> bool {
    #[cfg(any(board = "rpi4", board = "rpi_zero2w"))]
    if header::lines::exists(line) {
        return true;
    }
    cfg!(not(board = "rpi4")) && kernel::driver_policy::line_device(line).is_some()
}
/// Indicates whether task `i` may wait for interrupt `line`: it leads the process that owns the
/// device lease of the line.
pub(super) fn irq_ok(i: usize, line: u64) -> bool {
    #[cfg(any(board = "rpi4", board = "rpi_zero2w"))]
    if header::lines::allowed(i, line) {
        return true;
    }
    #[cfg(any(board = "qemu_virt", board = "rpi_zero2w"))]
    if leader(i)
        && kernel::driver_policy::line_device(line)
            .is_some_and(|dev| driver::device(DIR[i].pid.load(Acquire)) == Some(dev))
    {
        return true;
    }
    false
}
// Recheck after publishing the sleep intent. A mutation invalidates the
// previously computed alarm, even when it did not make a descriptor ready.
pub(super) fn ready(i: usize, p: u64, v: u64) -> bool {
    let mut lock = transaction();
    let t = table(group(i), &mut lock);
    t.version != v || !matches!(t.scan(i, p, 0, NONE), Ok((0, _)))
}
fn select(i: usize, p: u64, deadline: u64, limit: u64) -> Res {
    if !(1..=CAP as u64).contains(&limit) {
        return Err(3);
    }
    loop {
        if stopping(i) || DIR[i].cancel.load(Acquire) != 0 {
            return Err(7);
        }
        let (version, until) = {
            let mut lock = transaction();
            let t = table(group(i), &mut lock);
            let (n, alarm) = t.scan(i, p, limit as usize, deadline)?;
            if n != 0 {
                return Ok(n as u64);
            }
            if time::monotonic_ns() >= deadline {
                return Ok(0);
            }
            WAITING[i].store(1, Release);
            (t.version, alarm)
        };
        park(Block::Poll(p, version), until);
        WAITING[i].store(0, Release);
    }
}
fn fs() -> &'static kernel::ramfs::RamFs<'static> {
    unsafe { (*ptr::addr_of!(FS)).as_ref().unwrap() }
}
#[deny(unreachable_patterns)]
pub(super) fn call(i: usize, op: u64, a: u64, b: u64, c: u64) -> Res {
    if op == super::sysno::POLL_WAIT {
        return select(i, a, b, c);
    }
    if op == super::sysno::POLL_EVENT {
        return BATCH[i].get(a as usize).map(|v| v.load(Relaxed)).ok_or(3);
    }
    let g = group(i);
    let mut lock = transaction();
    let t = table(g, &mut lock);
    let tid = DIR[i].pid.load(Acquire);
    let ret = match op {
        super::sysno::FD_CREATE => {
            let (k, owner) = match a {
                1 => (Kind::Poll, NONE),
                2 => (Kind::Counter(b), NONE),
                3 => (Kind::Timer(b), NONE),
                4 => {
                    channel(i, b)?;
                    (Kind::Ipc(b), tid)
                }
                5 if b != 0 => (Kind::Signals(b), tid),
                6 if irq_ok(i, b) => (Kind::Irq(b), tid),
                7 => {
                    let reader = t.add(
                        Kind::Reader {
                            writer: 0,
                            data: None,
                        },
                        NONE,
                    )?;
                    let writer = match t.add(Kind::Writer(reader), NONE) {
                        Ok(w) => w,
                        Err(e) => {
                            t.close(reader)?;
                            return Err(e);
                        }
                    };
                    t.entries[slot(reader)].k = Kind::Reader { writer, data: None };
                    return Ok(reader);
                }
                8 if bare_client::level(i, b as usize).is_some() => (Kind::Bare(b as usize), tid),
                10 if shm::tcp_level(i, b, c).is_some() => (Kind::Tcp(b, c), tid),
                9 if shm::udp_level(i, b, c).is_some() => (Kind::Udp(b, c), tid),
                11 if console::serves(i) => (Kind::Console, tid),
                _ => return Err(8),
            };
            return t.add(k, owner);
        }
        super::sysno::POLL_ADD..=super::sysno::POLL_DEL => t.ctl(op, a, b, c)?,
        super::sysno::FD_CLOSE => t.close(a)?,
        super::sysno::FD_READ => match t.get(a)?.k {
            Kind::Counter(0) => return Err(2),
            Kind::Counter(v) => {
                t.entries[slot(a)].k = Kind::Counter(0);
                v
            }
            Kind::Timer(v) if v != NONE && time::monotonic_ns() >= v => {
                t.entries[slot(a)].k = Kind::Timer(NONE);
                1
            }
            Kind::Timer(_) => return Err(2),
            Kind::Reader {
                writer,
                data: Some(v),
            } => {
                t.entries[slot(a)].k = Kind::Reader { writer, data: None };
                v
            }
            Kind::Reader { writer, data: None } => {
                return Err(if t.get(writer).is_ok() { 2 } else { 7 });
            }
            _ => return Err(3),
        },
        super::sysno::FD_WRITE => {
            match t.get(a)?.k {
                Kind::Counter(v) if b != 0 => {
                    t.entries[slot(a)].k = Kind::Counter(v.checked_add(b).ok_or(2u64)?)
                }
                Kind::Timer(_) => t.entries[slot(a)].k = Kind::Timer(b),
                Kind::Writer(r) => match t.get(r).map(|e| e.k) {
                    Ok(Kind::Reader { data: None, .. }) => {
                        t.entries[slot(r)].k = Kind::Reader {
                            writer: a,
                            data: Some(b),
                        }
                    }
                    Ok(_) => return Err(2),
                    Err(_) => return Err(7),
                },
                _ => return Err(3),
            };
            0
        }
        super::sysno::PIPE_PEER => {
            return match t.get(a)?.k {
                Kind::Reader { writer, .. } => Ok(writer),
                _ => Err(3),
            };
        }
        super::sysno::FILE_OPEN if g == 0 => {
            let mut path = Packet::EMPTY;
            if b == 0 || b > 255 || !el0::job_input(i, a, b, &mut path) {
                return Err(3);
            }
            let path = &path.data[..b as usize];
            if !path.starts_with(b"/")
                || path.split(|&v| v == b'/').any(|v| v == b".." || v == b".")
                || path.contains(&0)
            {
                return Err(3);
            }
            let k = if let Ok(data) = fs().read(path) {
                Kind::File(data)
            } else {
                Kind::Directory(fs().directory(Default::default(), path).map_err(|_| 3u64)?)
            };
            let fd = t.add(k, NONE)?;
            let mut name = [0; 256];
            name[..path.len()].copy_from_slice(path);
            unsafe { PATHS[slot(fd)] = name }
            return Ok(fd);
        }
        super::sysno::FILE_READ => {
            return match t.get(a)?.k {
                Kind::File(data) => Ok(data.get(b as usize).map_or(256, |&v| v as u64)),
                Kind::Directory(dir) => Ok(fs()
                    .read_dir_at(dir, b".")
                    .map_err(|_| 3u64)?
                    .nth(b as usize)
                    .and_then(|e| e.name.get(c as usize).copied())
                    .map_or(256, |v| v as u64)),
                _ => Err(3),
            };
        }
        _ => return Err(8),
    };
    t.version = t.version.wrapping_add(1);
    wake(g);
    Ok(ret)
}

// Only PID 0 may open RAMFS paths. No path or kernel pointer crosses the
// inspection boundary until both PID and descriptor generations match.
static mut PATHS: [[u8; 256]; CAP] = [[0; 256]; CAP];
pub(crate) fn inspect(op: u64, p: u64, key: u64, out: &mut [u8; 256]) -> Result<usize, i64> {
    let mut lock = transaction();
    if op == 0 {
        let pid = (0..N)
            .filter_map(|j| {
                let id = DIR[j].pid.load(Acquire);
                (leader(j) && index(id) == j && live(id)).then_some(id)
            })
            .nth(key as usize)
            .ok_or(-2i64)?;
        out[..8].copy_from_slice(&pid.to_le_bytes());
        return Ok(8);
    }
    let g = index(p);
    if !live(p) || !leader(g) {
        return Err(-2);
    }
    let t = table(g, &mut lock);
    match op {
        1 => Ok(0),
        2 => {
            let fd = t
                .entries
                .iter()
                .filter(|e| e.fd != 0)
                .nth(key as usize)
                .ok_or(-2i64)?
                .fd;
            out[..8].copy_from_slice(&fd.to_le_bytes());
            Ok(8)
        }
        3 => {
            let e = t.get(key).map_err(|_| -2i64)?;
            let label: &[u8] = match e.k {
                Kind::File(_) | Kind::Directory(_) => {
                    if g != 0 {
                        return Err(-2);
                    }
                    *out = unsafe { PATHS[slot(key)] };
                    return Ok(out.iter().position(|&b| b == 0).unwrap_or(256));
                }
                Kind::Poll => b"bpoll",
                Kind::Counter(_) => b"event",
                Kind::Timer(_) => b"timer",
                Kind::Reader { .. } => b"pipe:read",
                Kind::Writer(_) => b"pipe:write",
                Kind::Signals(_) => b"signal",
                Kind::Ipc(_) => b"ipc",
                Kind::Irq(_) => b"irq",
                Kind::Bare(_) => b"bare",
                Kind::Tcp(..) => b"socket:tcp",
                Kind::Udp(..) => b"socket:udp",
                Kind::Console => b"console",
                Kind::Empty => return Err(-2),
            };
            out[..label.len()].copy_from_slice(label);
            Ok(label.len())
        }
        _ => Err(-22),
    }
}
