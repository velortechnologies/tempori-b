//! Supervisor and registry for `user=usb`.
//!
//! Spawns `/sbin/usbd` and grants it `Device::Usb0`. `usbd` registers `/bird/dev/sda` each time a
//! disk appears and withdraws it when the disk is unplugged. For each new disk the supervisor
//! runs the peer `/sbin/blkread`, which never holds `Usb0`.
//!
//! One bpoll loop serves all sources: the messages of `usbd`, the `OPEN` handshake of the clients
//! and the vfsd bridge with the device bits (40) and the USB sysfs values (176..=179). The loop
//! never blocks on one process, so `usbd` can always report.
//!
//! The boot request waits until the first disk passed the peer check, until `usbd` reports an
//! empty bus, or until [`START_NS`] passed. A slow or broken disk does not stop the boot.
//!
//! Requires Driver SDK ENABLE=1 (wired in kernel when `user=usb`) and, for
//! qemu-xhci, `USB_XHCI=1` so BAR0 exists at bind time.
//!
//! The `usb_hold` build option also starts `blkread` as a long-running client. The hotplug test
//! uses it to hold a session across an unplug. A third `blkread` exits with a read in flight.
//! With `slow_console` the first console event after that exit is served after 6 s.
#![no_std]
#![no_main]

use tempori::{
    bootctl,
    bpoll::{Bpoll, Event, Fd, HANGUP, READABLE, Token, WRITABLE},
    devfs::{BlockInfo, Notice, Notices, OPEN, SDA_ID},
    driver::{Device, grant},
    dynamic::*,
    exit, inspect,
    line::Line,
    process::*,
    write,
};

const USBD: &[u8] = b"/sbin/usbd";
const BLKREAD: &[u8] = b"/sbin/blkread";
/// Kernel code of an expired deadline.
const TIMED_OUT: u64 = 6;
/// `send` code of a full slot.
const SLOT_FULL: u64 = 2;
/// `connect` code of an existing channel.
const CONNECTED: u64 = 2;
/// Error of an `OPEN` request that `usbd` cannot serve now.
const NO_DISK: u64 = 3;
/// Reply to a refused `OPEN`.
const DENIED: u64 = u64::MAX;

/// Boot request. Its reply lets the shell start.
const START: u64 = 1;
/// Bridge code of the devfs bit mask.
const DEVFS_BITS: u64 = 40;
/// Bridge codes of the USB sysfs values.
const SYS_BACKEND: u64 = 176;
const SYS_PORTS: u64 = 177;
const SYS_BLOCKS: u64 = 178;
const SYS_BLOCK_LEN: u64 = 179;
/// Request that ends the registry.
const SHUTDOWN: u64 = 255;
/// `vfsd` bit of the `sda` device node.
const SDA_BIT: u64 = 1 << 16;

/// Longest wait of the boot request. The kernel gives up after 5 s and then closes the bridge.
const START_NS: u64 = 4_000_000_000;
/// Longest run of the peer check.
const CHECK_NS: u64 = 10_000_000_000;

const USBD_TOKEN: Token = Token(0);
const CONSOLE_TOKEN: Token = Token(1);
const FIRST_CLIENT: u32 = 2;
const MAX_CLIENTS: usize = 3;

fn deadline() -> u64 {
    now() + 1_000_000_000
}

fn spawn_held(path: &[u8], cpu: u8, arg: u64) -> Pid {
    Launch {
        cpu,
        priority: 12,
        policy: Policy::Fifo,
        held: true,
        peer: None,
    }
    .spawn(path, arg)
    .unwrap()
}

fn fail(msg: &[u8], code: u64) -> ! {
    write(msg);
    exit(code)
}

fn drain(p: Pid) {
    let _ = kill(p);
    let _ = wait(p, deadline());
}

/// What a `blkread` process does. The value is its start argument.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Role {
    /// Checks one disk and exits.
    Check = 0,
    /// Reads in a loop and opens the next disk after an unplug.
    #[cfg(usb_hold)]
    Hold = 1,
    /// Exits with a read in flight.
    #[cfg(usb_hold)]
    Leave = 2,
}

#[derive(Clone, Copy)]
struct Client {
    pid: Pid,
    fd: Fd,
    /// Never reused. An event of an ended client in the same batch must not reach its successor.
    token: Token,
    role: Role,
    /// Disk that was present at the start.
    generation: u32,
    deadline: u64,
    /// The `OPEN` request waits for a free slot of `usbd`.
    asks: bool,
}

struct Supervisor {
    cpu: u8,
    poll: Bpoll,
    usbd: Option<Pid>,
    usbd_fd: Fd,
    notices: Notices,
    sda: Option<BlockInfo>,
    /// Counts the registered disks.
    generation: u32,
    /// Last disk that got a peer check.
    checked: u32,
    clients: [Option<Client>; MAX_CLIENTS],
    next_token: u32,
    booted: bool,
    /// Deadline of a boot request that waits for its reply.
    start: Option<u64>,
    /// The next console event waits longer than the boot shell.
    #[cfg(slow_console)]
    stall: bool,
}

impl Supervisor {
    fn new(cpu: u8, usbd: Pid) -> Result<Self, u64> {
        let poll = Bpoll::new()?;
        let usbd_fd = Fd::ipc(usbd)?;
        poll.register(usbd_fd, USBD_TOKEN, READABLE)?;
        poll.register(Fd::console()?, CONSOLE_TOKEN, READABLE)?;
        Ok(Self {
            cpu,
            poll,
            usbd: Some(usbd),
            usbd_fd,
            notices: Notices::default(),
            sda: None,
            generation: 0,
            checked: 0,
            #[cfg(slow_console)]
            stall: false,
            clients: [None; MAX_CLIENTS],
            next_token: FIRST_CLIENT,
            booted: false,
            start: None,
        })
    }

    fn run(mut self) -> ! {
        loop {
            let mut events = [Event::default(); MAX_CLIENTS + 2];
            let ready = match self.poll.wait(&mut events, self.next_deadline()) {
                Ok(n) => n,
                Err(TIMED_OUT) => 0,
                Err(e) => fail(b"usbinit: wait failed\n", e),
            };
            for event in &events[..ready] {
                match event.token {
                    USBD_TOKEN => self.on_usbd(event.flags),
                    CONSOLE_TOKEN => self.on_console(),
                    token => self.on_client(token, event.flags),
                }
            }
            self.expire();
            self.check_disk();
        }
    }

    fn next_deadline(&self) -> u64 {
        let clients = self.clients.iter().flatten().map(|c| c.deadline);
        clients.fold(self.start.unwrap_or(u64::MAX), u64::min)
    }

    /// Lets a late boot go on and stops a peer check that takes too long. The exit of that check
    /// then counts as a failure.
    fn expire(&mut self) {
        let t = now();
        if self.start.is_some_and(|start| t >= start) {
            write(b"usbinit: boot goes on without the disk check\n");
            self.finish_boot();
        }
        for client in self.clients.iter_mut().flatten() {
            if t >= client.deadline {
                client.deadline = u64::MAX;
                let _ = kill(client.pid);
            }
        }
    }

    fn on_usbd(&mut self, flags: u32) {
        let Some(usbd) = self.usbd else {
            return;
        };
        while let Ok(word) = recv(usbd, now()) {
            match self.notices.push(word) {
                Ok(None) => {}
                Ok(Some(Notice::Registered(sda))) => {
                    let mut line =
                        Line::new(b"usbinit: registered /bird/dev/sda blocks=").dec(sda.blocks);
                    write(line.bytes());
                    self.generation += 1;
                    self.sda = Some(sda);
                }
                Ok(Some(Notice::Removed)) => {
                    write(b"usbinit: removed /bird/dev/sda\n");
                    self.sda = None;
                }
                Ok(Some(Notice::NoDevice)) => {
                    write(b"usbinit: no /bird/dev/sda\n");
                    self.finish_boot();
                }
                Err(_) => write(b"usbinit: unknown usbd message\n"),
            }
        }
        if flags & HANGUP != 0 {
            let _ = self.poll.unregister(self.usbd_fd);
        } else if flags & WRITABLE != 0 {
            for slot in 0..MAX_CLIENTS {
                if self.clients[slot].is_some_and(|c| c.asks) {
                    self.answer_open(slot);
                }
            }
            self.watch_usbd();
        }
    }

    /// Waits for a free slot of `usbd` only while a client needs it.
    fn watch_usbd(&self) {
        let asks = self.clients.iter().flatten().any(|c| c.asks);
        let mask = if asks { READABLE | WRITABLE } else { READABLE };
        let _ = self.poll.modify(self.usbd_fd, USBD_TOKEN, mask);
    }

    /// Starts the peer check for a disk that had none.
    fn check_disk(&mut self) {
        let running = self.clients.iter().flatten().any(|c| c.role == Role::Check);
        if self.sda.is_some() && self.checked != self.generation && !running {
            self.checked = self.generation;
            self.start_client(Role::Check, now() + CHECK_NS);
        }
    }

    fn start_client(&mut self, role: Role, deadline: u64) {
        let Some(slot) = self.clients.iter().position(Option::is_none) else {
            return;
        };
        let pid = spawn_held(BLKREAD, self.cpu, role as u64);
        let fd = Fd::ipc(pid).unwrap();
        let token = Token(self.next_token);
        self.next_token += 1;
        self.poll.register(fd, token, READABLE).unwrap();
        self.clients[slot] = Some(Client {
            pid,
            fd,
            token,
            role,
            generation: self.generation,
            deadline,
            asks: false,
        });
        resume(pid).unwrap();
    }

    /// Answers the `OPEN` request of a client.
    fn on_client(&mut self, token: Token, flags: u32) {
        let found = self
            .clients
            .iter()
            .enumerate()
            .find_map(|(slot, c)| c.filter(|c| c.token == token).map(|c| (slot, c)));
        let Some((slot, client)) = found else {
            return;
        };
        if let Ok(req) = recv(client.pid, now()) {
            if req == OPEN | SDA_ID {
                self.answer_open(slot);
                self.watch_usbd();
            } else {
                let _ = send(client.pid, DENIED);
            }
        }
        if flags & HANGUP != 0 {
            let _ = self.poll.unregister(client.fd);
        }
    }

    /// Replies to the `OPEN` request in `slot`, or keeps it while the slot of `usbd` is full.
    fn answer_open(&mut self, slot: usize) {
        let Some(pid) = self.clients[slot].map(|c| c.pid) else {
            return;
        };
        let result = self.introduce(pid);
        if let Some(client) = &mut self.clients[slot] {
            client.asks = result == Err(SLOT_FULL);
        }
        if result != Err(SLOT_FULL) {
            let _ = send(pid, result.unwrap_or(DENIED));
        }
    }

    /// Announces `client` to `usbd` and returns the pid of `usbd`.
    fn introduce(&self, client: Pid) -> Result<Pid, u64> {
        let usbd = self.usbd.filter(|_| self.sda.is_some()).ok_or(NO_DISK)?;
        match connect(client, usbd) {
            Ok(_) | Err(CONNECTED) => {}
            Err(_) => return Err(NO_DISK),
        }
        send(usbd, client).map(|_| usbd)
    }

    fn on_console(&mut self) {
        // The boot shell gives up after 5 s and withdraws the request behind this event.
        #[cfg(slow_console)]
        if core::mem::take(&mut self.stall) {
            sleep_until(now() + 6_000_000_000);
        }
        // The shell can withdraw the request after the event. Then there is nothing to serve.
        let Ok(cmd) = bootctl::next_until(0) else {
            return;
        };
        if cmd >> 63 != 0 {
            self.on_exit(cmd & !(1 << 63));
            return;
        }
        let value = match (cmd, self.sda) {
            (START, _) if !self.booted => {
                self.start = Some(now() + START_NS);
                return;
            }
            (START, _) => 0,
            (DEVFS_BITS, _) => self.sda.map_or(0, |_| SDA_BIT),
            (SYS_BACKEND, Some(s)) => s.info & 0xff,
            (SYS_PORTS, Some(s)) => (s.info >> 16) & 0xffff,
            (SYS_BLOCKS, Some(s)) => s.blocks,
            (SYS_BLOCK_LEN, Some(s)) => s.block_len,
            (SHUTDOWN, _) => {
                for client in self.clients.iter().flatten() {
                    drain(client.pid);
                }
                if let Some(usbd) = self.usbd {
                    drain(usbd);
                }
                bootctl::reply(0).unwrap();
                exit(0)
            }
            _ => u64::MAX,
        };
        bootctl::reply(value).unwrap();
    }

    fn on_exit(&mut self, pid: Pid) {
        let status = wait(pid, deadline());
        if self.usbd == Some(pid) {
            self.usbd = None;
            self.sda = None;
            for slot in 0..MAX_CLIENTS {
                if self.clients[slot].is_some_and(|c| c.asks) {
                    self.answer_open(slot);
                }
            }
            if !self.booted {
                fail(b"usbinit: usbd did not register\n", 232);
            }
            write(b"usbinit: usbd stopped\n");
            return;
        }
        let exited = self
            .clients
            .iter_mut()
            .find(|c| c.is_some_and(|c| c.pid == pid));
        let Some(client) = exited.and_then(Option::take) else {
            return;
        };
        let _ = self.poll.unregister(client.fd);
        let _ = client.fd.close();
        match client.role {
            Role::Check => self.on_verdict(client, status == Ok(0)),
            #[cfg(usb_hold)]
            Role::Hold => write(b"usbinit: hold client stopped\n"),
            #[cfg(usb_hold)]
            Role::Leave => {
                #[cfg(slow_console)]
                {
                    self.stall = true;
                }
            }
        }
    }

    fn on_verdict(&mut self, client: Client, passed: bool) {
        if passed {
            write(b"usbinit: peer read OK\n");
            #[cfg(usb_hold)]
            if !self.clients.iter().flatten().any(|c| c.role == Role::Hold) {
                self.start_client(Role::Hold, u64::MAX);
                self.start_client(Role::Leave, u64::MAX);
            }
        } else if self.sda.is_none() || client.generation != self.generation {
            write(b"usbinit: peer lost /bird/dev/sda\n");
            if self.sda.is_some() {
                // The next disk gets its own check, and the boot waits for it.
                return;
            }
        } else {
            write(b"usbinit: peer read failed\n");
        }
        self.finish_boot();
    }

    fn finish_boot(&mut self) {
        if self.booted {
            return;
        }
        self.booted = true;
        write(b"usbinit: registry online\n");
        if self.start.take().is_some() {
            bootctl::reply(0).unwrap();
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(_args: *const u64) -> ! {
    write(b"usbinit: supervisor online\n");
    let sys = inspect::system().unwrap();
    let cpu = (1..sys.cpus)
        .rev()
        .find(|&n| sys.role(n) == Some(inspect::Role::Shared))
        .unwrap() as u8;

    let usbd = spawn_held(USBD, cpu, 0);
    grant(usbd, Device::Usb0).unwrap_or_else(|_| fail(b"usbinit: grant Usb0 failed\n", 230));
    assert_eq!(grant(usbd, Device::Usb0), Err(2));
    let supervisor =
        Supervisor::new(cpu, usbd).unwrap_or_else(|e| fail(b"usbinit: wait set failed\n", e));
    resume(usbd).unwrap();
    supervisor.run()
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    write(b"usbinit: panic\n");
    exit(233)
}
