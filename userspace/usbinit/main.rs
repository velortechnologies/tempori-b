//! Supervisor and registry for `user=usb`.
//!
//! Spawns `/sbin/usbd`, grants `Device::Usb0`, and waits until `usbd` registers `/bird/dev/sda`.
//! Then it spawns the peer `/sbin/blkread`, which never holds `Usb0`, and hands it the `usbd`
//! pid through the `OPEN` handshake. After that it answers the vfsd bridge: device bits (40) and
//! the USB sysfs values (176..=179).
//!
//! Requires Driver SDK ENABLE=1 (wired in kernel when `user=usb`) and, for
//! qemu-xhci, `USB_XHCI=1` so BAR0 exists at bind time.
#![no_std]
#![no_main]

use tempori::{
    bootctl,
    devfs::{NO_DEVICE, OPEN, REGISTER, SDA_ID},
    driver::{Device, grant},
    dynamic::*,
    exit, inspect,
    process::*,
    write,
};

const USBD: &[u8] = b"/sbin/usbd";
const BLKREAD: &[u8] = b"/sbin/blkread";

/// Boot request to start the services. `_start` starts them before `serve`.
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

fn deadline() -> u64 {
    now() + 1_000_000_000
}

fn spawn_held(path: &[u8], cpu: u8) -> Pid {
    Launch {
        cpu,
        priority: 12,
        policy: Policy::Fifo,
        held: true,
        peer: None,
    }
    .spawn(path, 0)
    .unwrap()
}

fn write_dec(mut v: u64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    write(&buf[i..]);
}

/// What `usbd` reported when it registered `sda`.
#[derive(Clone, Copy)]
struct Sda {
    blocks: u64,
    block_len: u64,
    /// `backend | speed << 8 | port << 16 | hub_port << 24`.
    info: u64,
}

fn fail(msg: &[u8], code: u64) -> ! {
    write(msg);
    exit(code)
}

fn drain(p: Pid) {
    let _ = kill(p);
    let _ = wait(p, deadline());
}

/// Waits for `REGISTER | SDA_ID` and the three info words, or `NO_DEVICE`.
fn await_registration(usbd: Pid) -> Option<Sda> {
    match recv(usbd, now() + 30_000_000_000) {
        Ok(NO_DEVICE) => None,
        Ok(m) if m == REGISTER | SDA_ID => {
            let mut words = [0u64; 3];
            for w in &mut words {
                *w = recv(usbd, deadline())
                    .unwrap_or_else(|_| fail(b"usbinit: usbd registration cut short\n", 235));
            }
            Some(Sda {
                blocks: words[0],
                block_len: words[1],
                info: words[2],
            })
        }
        _ => fail(b"usbinit: usbd did not register\n", 232),
    }
}

/// Runs the `OPEN` handshake for the peer and waits for its verdict.
fn run_peer(cpu: u8, usbd: Pid) -> bool {
    let client = spawn_held(BLKREAD, cpu);
    resume(client).unwrap();
    let ok = (|| {
        let req = recv(client, deadline()).ok()?;
        if req != OPEN | SDA_ID {
            let _ = send(client, u64::MAX);
            return None;
        }
        connect(client, usbd).ok()?;
        send(usbd, client).ok()?;
        send(client, usbd).ok()?;
        (wait(client, now() + 10_000_000_000).ok()? == 0).then_some(())
    })()
    .is_some();
    if !ok {
        drain(client);
    }
    ok
}

fn serve(usbd: Pid, mut sda: Option<Sda>) -> ! {
    loop {
        let cmd = bootctl::next().unwrap();
        if cmd >> 63 != 0 {
            if cmd & !(1 << 63) == usbd {
                let _ = wait(usbd, deadline());
                sda = None;
            }
            continue;
        }
        let value = match (cmd, sda) {
            (START, _) => 0,
            (DEVFS_BITS, _) => sda.map_or(0, |_| SDA_BIT),
            (SYS_BACKEND, Some(s)) => s.info & 0xff,
            (SYS_PORTS, Some(s)) => (s.info >> 16) & 0xffff,
            (SYS_BLOCKS, Some(s)) => s.blocks,
            (SYS_BLOCK_LEN, Some(s)) => s.block_len,
            (SHUTDOWN, _) => {
                if sda.is_some() {
                    drain(usbd);
                }
                bootctl::reply(0).unwrap();
                exit(0)
            }
            _ => u64::MAX,
        };
        bootctl::reply(value).unwrap();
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

    let usbd = spawn_held(USBD, cpu);
    grant(usbd, Device::Usb0).unwrap_or_else(|_| fail(b"usbinit: grant Usb0 failed\n", 230));
    assert_eq!(grant(usbd, Device::Usb0), Err(2));
    resume(usbd).unwrap();

    let sda = await_registration(usbd);
    let Some(info) = sda else {
        write(b"usbinit: no /bird/dev/sda\n");
        drain(usbd);
        write(b"usbinit: registry online\n");
        serve(usbd, None)
    };
    write(b"usbinit: registered /bird/dev/sda blocks=");
    write_dec(info.blocks);
    write(b"\n");

    if !run_peer(cpu, usbd) {
        fail(b"usbinit: peer read failed\n", 234);
    }
    write(b"usbinit: peer read OK\n");
    write(b"usbinit: registry online\n");
    serve(usbd, sda)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    write(b"usbinit: panic\n");
    exit(233)
}
