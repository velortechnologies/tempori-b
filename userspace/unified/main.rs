//! PID 0. Owns launch/lease/reap rights; service policy is in procd.
#![no_std]
#![no_main]
#[path = "../netctl.rs"]
mod netctl;
use tempori::{
    bootctl,
    driver::{self, Device},
    dynamic::*,
    exit, inspect,
    process::*,
};
const NO: u64 = u64::MAX;
fn spawn(cpu: u8, peer: Option<Pid>, path: &[u8], arg: u64) -> Result<Pid, u64> {
    Launch {
        cpu,
        priority: 12,
        policy: Policy::Fifo,
        held: true,
        peer,
    }
    .spawn(path, arg)
}
fn limit() -> u64 {
    now() + 2_000_000_000
}
fn drain(p: &mut Pid) -> Result<(), u64> {
    if *p != NO {
        let _ = kill(*p);
        wait(*p, limit())?;
        *p = NO;
    }
    Ok(())
}
/// Outlasts the 5 s wait of the kernel console bridge.
#[cfg(slow_console)]
fn stall() {
    sleep_until(now() + 6_000_000_000)
}
struct Services {
    p: [Pid; 6],
    cpu: u8,
}
impl Services {
    fn stop(&mut self, k: usize) -> Result<(), u64> {
        if k == 1 {
            return drain(&mut self.p[5]);
        }
        for n in [4, 2, 3] {
            drain(&mut self.p[n])?
        }
        Ok(())
    }
    fn launch(&mut self, k: usize) -> Result<(), u64> {
        if k == 1 {
            let x = spawn(1, None, b"/sbin/beacon", 0)?;
            self.p[5] = x;
            resume(x)?;
            return if recv(x, limit())? == 1 {
                Ok(())
            } else {
                Err(5)
            };
        }
        let stack = spawn(1, None, b"/sbin/netd", 3)?;
        self.p[2] = stack;
        let nic = spawn(self.cpu, Some(stack), b"/sbin/virtio-netd", 3)?;
        self.p[3] = nic;
        let app = spawn(1, Some(stack), b"/sbin/udpd", 3)?;
        self.p[4] = app;
        driver::grant(nic, Device::Virtio0)?;
        send(stack, nic)?;
        resume(stack)?;
        send_until(stack, app, limit())?;
        resume(app)?;
        resume(nic)?;
        for peer in [nic, stack, app] {
            if recv(peer, limit())? != 1 {
                return Err(5);
            }
        }
        Ok(())
    }
    fn manage(&mut self, cmd: u64) -> Result<(), u64> {
        let k = (cmd & 1) as usize;
        let manager = self.p[1];
        send(manager, cmd)?;
        let action = recv(manager, limit())?;
        match action {
            0 => return Ok(()),
            1 if self.p[if k == 0 { 2 } else { 5 }] != NO => return Ok(()),
            1 => (),
            2 => self.stop(k)?,
            3 => return self.stop(k),
            _ => return Err(3),
        }
        if let Err(e) = self.launch(k) {
            self.stop(k)?;
            return Err(e);
        }
        Ok(())
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    #[cfg(fd_test)]
    {
        use tempori::bpoll::{Fd,Bpoll};
        let file=Fd::open(b"/etc/hostname").unwrap();
        assert_eq!(file.read_at(0),Ok(Some(b't')));
        let dir=Fd::open(b"/etc").unwrap();
        assert_eq!(dir.entry(0,&mut [0;32]),Ok(8));
        let _poll=Bpoll::new().unwrap();
        Fd::event(1).unwrap().close().unwrap();
    }
    let sys = inspect::system().unwrap();
    let cpu = (1..sys.cpus)
        .rev()
        .find(|&n| sys.role(n) == Some(inspect::Role::Shared))
        .unwrap() as u8;
    let manager = spawn(1, None, b"/sbin/procd", 0).unwrap();
    resume(manager).unwrap();
    let mut s = Services {
        cpu,
        p: [0, manager, NO, NO, NO, NO],
    };
    let mut bridge = netctl::Bridge::default();
    loop {
        let cmd = bootctl::next().unwrap();
        if cmd >> 63 != 0 {
            let pid = cmd & !(1 << 63);
            if pid == manager {
                exit(161)
            }
            let k = u64::from(pid == s.p[5]);
            let _ = s.manage(8 + k);
            continue;
        }
        let result = match cmd {
            92 | 93 | 100..=126 | 144..=159 | 180..=254 => bridge.call(s.p[2], cmd),
            1 => s.manage(10).and_then(|_| s.manage(11)).err().unwrap_or(0),
            2..=7 => s.manage(cmd).err().unwrap_or(0),
            40 => 0,
            16..=21 => s.p[cmd as usize - 16],
            255 => {
                s.stop(1).unwrap();
                s.stop(0).unwrap();
                drain(&mut s.p[1]).unwrap();
                bootctl::reply(0).unwrap();
                exit(0)
            }
            _ => 3,
        };
        // Hold a claimed request: the boot START and `enable beacon`.
        #[cfg(slow_console)]
        if matches!(cmd, 1 | 3) {
            stall()
        }
        bootctl::reply(result).unwrap();
        // Leave the next request unclaimed: after `enable net`.
        #[cfg(slow_console)]
        if cmd == 2 {
            stall()
        }
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(160)
}
