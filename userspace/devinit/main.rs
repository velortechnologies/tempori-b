//! Userspace registry behind vfsd and scheduled open. One physical BSC1.
#![no_std]
#![no_main]
#[path = "../netctl.rs"]
mod netctl;
use tempori::{
    bootctl, devfs,
    dynamic::*,
    exit,
    header::{Device, grant},
    process::*,
    write,
};
fn deadline() -> u64 {
    now() + 1_000_000_000
}
fn launch(cpu: u8, path: &[u8], arg: u64) -> Result<Pid, u64> {
    Launch {
        cpu,
        priority: 12,
        policy: Policy::Fifo,
        held: true,
        peer: None,
    }
    .spawn(path, arg)
}
fn drain(p: Pid) {
    if p == 0 {
        return;
    }
    let _ = kill(p);
    let _ = wait(p, deadline());
}
#[derive(Default)]
struct Registry {
    ec: Option<(u8, Pid)>,
    net: Option<[Pid; 3]>,
    gpio: Option<Pid>,
    bus: Option<(u8, Pid)>,
}
impl Registry {
    fn start_ec(&mut self, id: u8) -> Result<(), u64> {
        if self.net.is_some() || self.ec.is_some() {
            return Err(2);
        }
        let p = launch(2, b"/sbin/ethercatd", devfs::arg(id).ok_or(3u64)?)?;
        let res = (|| {
            grant(p, Device::Genet)?;
            resume(p)?;
            if recv(p, now() + 3_800_000_000)?
                != devfs::REGISTER | (tempori::ethercat::BASE + id as u64)
            {
                return Err(8);
            }
            self.ec = Some((id, p));
            Ok(())
        })();
        if res.is_err() {
            drain(p)
        }
        res
    }
    fn ec_client(&self, id: u8) -> Result<(), u64> {
        self.ec_launch(b"/sbin/ecprobe", devfs::arg(id).ok_or(3u64)?, None)
    }
    fn ec_launch(&self, path: &[u8], arg: u64, value: Option<u64>) -> Result<(), u64> {
        let p = launch(1, path, arg)?;
        let res = (|| {
            resume(p)?;
            if let Some(v) = value {
                send(p, v)?;
            }
            let req = recv(p, deadline())?;
            let Some((_, server)) = self
                .ec
                .filter(|(i, _)| req == devfs::OPEN | (tempori::ethercat::BASE + *i as u64))
            else {
                send(p, u64::MAX)?;
                return Err(3);
            };
            connect(p, server)?;
            let tag=if path==b"/sbin/motor-bench" {
                tempori::ethercat::BENCH_SESSION | if arg==1 {tempori::ethercat::BENCH_STROKE} else {0}
            }else{0};
            if p>>62!=0{return Err(3)}
            send(server,p|tag)?;
            send(p, server)?;
            if wait(p, now() + 4_000_000_000)? != 0 {
                return Err(5);
            }
            Ok(())
        })();
        if res.is_err() {
            drain(p)
        }
        res
    }
    fn probe(&self) -> Result<(), u64> {
        let pid = launch(3, b"/sbin/cyw43455", 0)?;
        if let Err(e) = grant(pid, Device::Wifi).and_then(|_| resume(pid).map(|_| ())) {
            drain(pid);
            return Err(e);
        }
        match wait(pid, now() + 3_500_000_000) {
            Ok(0) => Ok(()),
            Ok(e) => Err(e),
            Err(e) => {
                drain(pid);
                Err(e)
            }
        }
    }
    fn start_net(&mut self, existing: Option<Pid>) -> Result<(), u64> {
        if self.net.is_some() || self.ec.is_some() {
            return Err(2);
        }
        let stack = match existing {
            Some(p) => p,
            None => launch(1, b"/sbin/netd", 0)?,
        };
        let mut ids = [stack, 0, 0];
        let result = (|| {
            for (j, path, cpu) in [
                (1, b"/sbin/broadcom-genet".as_slice(), 2),
                (2, b"/sbin/udpd".as_slice(), 1),
            ] {
                ids[j] = Launch {
                    cpu,
                    priority: 12,
                    policy: Policy::Fifo,
                    held: true,
                    peer: Some(stack),
                }
                .spawn(path, 0)?;
            }
            grant(ids[1], Device::Genet)?;
            if existing.is_some() {
                netctl::attach(stack, false, ids[1], ids[2], 0)?
            } else {
                send(stack, ids[1])?;
                resume(stack)?;
                send_until(stack, ids[2], deadline())?;
            }
            resume(ids[2])?;
            resume(ids[1])?;
            Ok(())
        })();
        if result.is_err() {
            for p in ids
                .into_iter()
                .rev()
                .filter(|p| *p != 0 && Some(*p) != existing)
            {
                drain(p)
            }
        } else {
            self.net = Some(ids)
        }
        result
    }
    fn stop_net(&mut self) {
        if let Some([s, n, a]) = self.net.take() {
            drain(a);
            drain(s);
            drain(n)
        }
    }

    fn stop(&mut self) {
        if let Some((_, p)) = self.bus.take() {
            drain(p)
        }
    }
    fn start(&mut self, id: u8) -> Result<(), u64> {
        if self.bus.is_some() {
            return Err(2);
        }
        let p = launch(3, b"/sbin/i2cd", devfs::arg(id).ok_or(3u64)?)?;
        let result = (|| {
            grant(p, Device::I2c1)?;
            resume(p)?;
            // Only the intended lease holder can publish this node.
            let msg = recv(p, deadline())?;
            if msg != (devfs::REGISTER | u64::from(id)) {
                return Err(8);
            }
            self.bus = Some((id, p));
            Ok(())
        })();
        if result.is_err() {
            drain(p)
        }
        result
    }
    fn start_gpio(&mut self) -> Result<(), u64> {
        let p = launch(2, b"/sbin/gpiod", devfs::arg(0).unwrap())?;
        let res = (|| {
            grant(p, Device::Gpio)?;
            resume(p)?;
            if recv(p, deadline())? != devfs::REGISTER | 16 {
                return Err(8);
            }
            self.gpio = Some(p);
            Ok(())
        })();
        if res.is_err() {
            drain(p)
        }
        res
    }
    fn app(&self, gpio: bool) -> Result<(), u64> {
        let client = launch(
            1,
            if gpio {
                b"/sbin/imuread"
            } else {
                b"/sbin/imud"
            },
            gpio as u64,
        )?;
        let result = (|| {
            resume(client)?;
            let req = recv(client, deadline())?;
            let found = if gpio {
                self.gpio.filter(|_| req == (devfs::OPEN | 16))
            } else {
                self.bus
                    .filter(|(id, _)| req == (devfs::OPEN | *id as u64))
                    .map(|(_, p)| p)
            };
            let Some(pid) = found else {
                send(client, u64::MAX)?;
                return Err(3);
            };
            connect(client, pid)?;
            send(pid, client)?;
            send(client, pid)?;
            let status = wait(client, deadline())?;
            if status != 0 {
                return Err(5);
            }
            Ok(())
        })();
        if result.is_err() {
            drain(client)
        }
        result
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    let mut devices = Registry::default();
    let mut ctl = [0u8; 12];
    let mut used = 25usize;
    let mut key = [0u64; 4];
    let mut k = 65usize;
    let mut wifi: Option<(Pid, Pid, Pid, Pid)> = None;
    let mut reader = None;
    let mut image = None;
    let mut subscriber = 0;
    let mut bridge = netctl::Bridge::default();
    loop {
        let cmd = bootctl::next().unwrap();
        if cmd >> 63 != 0 {
            let p = cmd & !(1 << 63);
            if reader == Some(p) {
                reader = None;
                let _ = wait(p, deadline());
                continue;
            }
            if p == subscriber || devices.ec.is_some_and(|(_, s)| s == p) {
                if let Some(r) = reader.take() {
                    drain(r)
                }
            }

            let group = devices
                .net
                .as_mut()
                .filter(|g| g[2] == p)
                .map(|g| (g[0], &mut g[2]))
                .or_else(|| wifi.as_mut().filter(|w| w.3 == p).map(|w| (w.1, &mut w.3)));
            if let Some((stack, slot)) = group {
                let _ = wait(p, deadline());
                *slot = 0;
                if netctl::request(stack, 11 << 56, &[p]) != Ok(0) {
                    write(b"net: client cleanup failed\n")
                }
                continue;
            }
            if devices.net.is_some_and(|group| group.contains(&p)) {
                let [s, n, _] = devices.net.unwrap();
                write(if p == s {
                    b"netd exited\n"
                } else if p == n {
                    b"broadcom-genet exited\n"
                } else {
                    b"udpd exited\n"
                });
                let code = wait(p, deadline()).unwrap_or(u64::MAX);
                let mut msg = *b"exit 0x0000000000000000\n";
                for j in 0..16 {
                    msg[22 - j] = b"0123456789abcdef"[((code >> (4 * j)) & 15) as usize]
                }
                write(&msg);
                devices.stop_net();
                if let Some((w, _, d, app)) = wifi.take() {
                    for q in [w, d, app] {
                        if q != 0 {
                            drain(q)
                        }
                    }
                }
                continue;
            }
            if let Some((w, s, d, app)) = wifi
                && (p == w || p == s || p == app)
            {
                wifi = None;
                if let Some([_, n, a]) = devices.net.take() {
                    drain(n);
                    drain(a)
                }
                for q in [app, s, w] {
                    if q != p {
                        drain(q)
                    }
                }
                if d != 0 {
                    drain(d)
                }
            }
            if let Some((w, s, d, app)) = wifi
                && p == d
            {
                wifi = Some((w, s, 0, app));
                write(b"dhcpd exited\n");
            }
            if devices.ec.is_some_and(|(_, pid)| pid == p) {
                devices.ec = None
            }
            if devices.gpio == Some(p) {
                devices.gpio = None;
            }
            if devices.bus.is_some_and(|(_, pid)| pid == p) {
                devices.bus = None
            }
            let _ = wait(p, deadline());
            continue;
        }
        let value = match cmd {
            94 if reader.is_none() => (|| -> Result<(), u64> {
                let (_, _, _, app) = wifi.ok_or(3u64)?;
                let (0, server) = devices.ec.ok_or(3u64)? else {
                    return Err(3);
                };
                if app == 0 {
                    return Err(3);
                }
                if image.is_none() {
                    image = Some(tempori::shm::create(1)?);
                }
                let page = image.unwrap();
                if subscriber != app {
                    page.send_to(app, tempori::shm::Access::Read)?;
                    subscriber = app
                }
                let p = launch(1, b"/sbin/encoder", 0)?;
                let res = (|| -> Result<(), u64> {
                    page.send_to(p, tempori::shm::Access::ReadWrite)?;
                    resume(p)?;
                    if recv(p, deadline())? != devfs::OPEN | tempori::ethercat::BASE {
                        return Err(3);
                    }
                    connect(p, server)?;
                    send(server, p)?;
                    send(p, server)?;
                    if recv(p, now() + 2_000_000_000)? != 1 {
                        return Err(5);
                    }
                    Ok(())
                })();
                if res.is_err() {
                    drain(p)
                } else {
                    reader = Some(p)
                }
                res
            })()
            .err()
            .unwrap_or(0),
            95 => {
                if let Some(r) = reader.take() {
                    drain(r)
                }
                0
            }
            96 if reader.is_none() && matches!(devices.ec, Some((0,_))) =>
                devices.ec_launch(b"/sbin/motor-mode",0,None).err().unwrap_or(0),
            96 => 2,
            97 | 98 if reader.is_none() && matches!(devices.ec, Some((0,_))) =>
                devices.ec_launch(b"/sbin/motor-bench",cmd-97,None).err().unwrap_or(0),
            97 | 98 => 2,
            91 if reader.is_some() => 2,

            92 | 93 | 100..=126 | 144..=159 | 180..=254 => bridge.call(
                devices
                    .net
                    .map(|a| a[0])
                    .or_else(|| wifi.map(|w| w.1))
                    .unwrap_or(u64::MAX),
                cmd,
            ),
            1 => devices
                .start_gpio()
                .and_then(|_| devices.start(0))
                .err()
                .unwrap_or(0),
            46 | 48 => {
                key.fill(0);
                k = if cmd == 46 && wifi.is_none() { 0 } else { 65 };
                u64::from(wifi.is_some())
            }
            128..=143 if k < 64 => {
                key[k / 16] = (key[k / 16] << 4) | (cmd & 15);
                k += 1;
                0
            }
            47 if k == 64 => {
                k = 65;
                let res = (|| -> Result<(), u64> {
                    let existing = devices.net.map(|g| g[0]);
                    let s = match existing {
                        Some(p) => p,
                        None => launch(1, b"/sbin/netd", 4)?,
                    };
                    let pid = match (Launch {
                        cpu: 3,
                        priority: 12,
                        policy: Policy::Fifo,
                        held: true,
                        peer: Some(s),
                    })
                    .spawn(b"/sbin/cyw43455", 1)
                    {
                        Ok(p) => p,
                        Err(e) => {
                            if existing.is_none() {
                                drain(s);
                            }
                            return Err(e);
                        }
                    };
                    let d = match (Launch {
                        cpu: 1,
                        priority: 12,
                        policy: Policy::Fifo,
                        held: true,
                        peer: Some(s),
                    })
                    .spawn(b"/sbin/dhcpd", 0)
                    {
                        Ok(p) => p,
                        Err(e) => {
                            drain(pid);
                            if existing.is_none() {
                                drain(s);
                            }
                            return Err(e);
                        }
                    };
                    let app = match (Launch {
                        cpu: 1,
                        priority: 12,
                        policy: Policy::Fifo,
                        held: true,
                        peer: Some(s),
                    })
                    .spawn(b"/sbin/udpd", 4)
                    {
                        Ok(p) => p,
                        Err(e) => {
                            drain(pid);
                            drain(d);
                            if existing.is_none() {
                                drain(s);
                            }
                            return Err(e);
                        }
                    };
                    if let Err(e) = grant(pid, Device::Wifi)
                        .and_then(|_| {
                            if existing.is_some() {
                                netctl::attach(s, true, pid, app, d)
                            } else {
                                send(s, pid)?;
                                resume(s)?;
                                send_until(s, d, deadline())?;
                                send_until(s, app, deadline())?;
                                Ok(())
                            }
                        })
                        .and_then(|_| resume(app))
                        .and_then(|_| resume(d))
                        .and_then(|_| resume(pid).map(|_| ()))
                        .and_then(|_| {
                            for &v in &key {
                                send_until(pid, v, deadline())?;
                            }
                            Ok(())
                        })
                    {
                        drain(app);
                        drain(pid);
                        drain(d);
                        if existing.is_none() {
                            drain(s);
                        }
                        return Err(e);
                    }
                    wifi = Some((pid, s, d, app));
                    Ok(())
                })();
                for v in &mut key {
                    unsafe { core::ptr::write_volatile(v, 0) }
                }
                res.err().unwrap_or(0)
            }
            90 => {
                ctl.fill(0);
                used = 0;
                0
            }
            160..=175 if used < 24 => {
                ctl[used / 2] = (ctl[used / 2] << 4) | (cmd as u8 & 15);
                used += 1;
                0
            }
            91 if used == 24 => {
                used = 25;
                devices
                    .ec_launch(
                        b"/sbin/ecat-ctl",
                        u64::from_le_bytes(ctl[..8].try_into().unwrap()),
                        (ctl[1] == 9)
                            .then(|| u32::from_le_bytes(ctl[8..].try_into().unwrap()) as u64),
                    )
                    .err()
                    .unwrap_or(0)
            }
            70..=79 => devices.start_ec((cmd - 70) as u8).err().unwrap_or(0),
            80..=89 => devices.ec_client((cmd - 80) as u8).err().unwrap_or(0),
            45 => {
                let id = devices.ec.map_or(0, |(id, _)| id);
                (if devices.ec.is_none() {
                    devices.start_ec(id)
                } else {
                    Ok(())
                })
                .and_then(|_| devices.ec_client(id))
                .err()
                .unwrap_or(0)
            }
            44 => devices.probe().err().unwrap_or(0),
            43 => devices.start_net(wifi.map(|w| w.1)).err().unwrap_or(0),
            40 => {
                devices.bus.map_or(0, |(id, _)| 256 + id as u64)
                    | devices.ec.map_or(0, |(id, _)| ((id as u64) + 1) << 10)
                    | if devices.gpio.is_some() { 512 } else { 0 }
            }
            41 | 42 => devices.app(cmd == 42).err().unwrap_or(0),
            50..=59 => devices.start((cmd - 50) as u8).err().unwrap_or(0),
            60..=69 => {
                devices.stop();
                devices.start((cmd - 60) as u8).err().unwrap_or(0)
            }
            255 => {
                if let Some(r) = reader.take() {
                    drain(r)
                }
                if let Some((_, p)) = devices.ec.take() {
                    drain(p)
                }
                if let Some((w, s, d, a)) = wifi.take() {
                    for q in [w, d, a] {
                        if q != 0 {
                            drain(q)
                        }
                    }
                    if devices.net.is_none() {
                        drain(s)
                    }
                }
                devices.stop_net();
                devices.stop();
                if let Some(p) = devices.gpio.take() {
                    drain(p)
                }
                bootctl::reply(0).unwrap();
                exit(0)
            }
            _ => u64::MAX,
        };
        bootctl::reply(value).unwrap();
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    write(b"devinit: fault\n");
    exit(217)
}
