#![no_std]
#![no_main]
#[path = "../netctl.rs"]
mod netctl;
mod test_link;
use tempori::{
    driver::{self, Device},
    dynamic::*,
    exit, inspect,
    process::*,
    write,
};
const DRIVER: &[u8] = b"/sbin/virtio-netd";
fn launch(cpu: u8, peer: Option<Pid>, path: &[u8], mode: u64) -> Pid {
    Launch {
        cpu,
        priority: 12,
        policy: Policy::Fifo,
        held: true,
        peer,
    }
    .spawn(path, mode)
    .unwrap()
}
fn finish(p: Pid, expected: u64, deadline: u64) {
    let code = wait(p, deadline).unwrap_or_else(|_| exit(140));
    if code != expected {
        exit(if code > 0 && code < 256 { code } else { 141 })
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(args: *const u64) -> ! {
    let test = unsafe { args.read_unaligned() };
    if test == 55 {
        test_link::run(unsafe { args.add(1).read_unaligned() })
    }
    let sys = inspect::system().unwrap();
    let cpu = (1..sys.cpus)
        .rev()
        .find(|&n| sys.role(n) == Some(inspect::Role::Shared))
        .unwrap() as u8;
    let baseline = inspect::memory().unwrap().free_pages;
    if test != 0 {
        let d = launch(cpu, None, DRIVER, 2);
        driver::grant(d, Device::Virtio0).unwrap();
        resume(d).unwrap();
        finish(d, FAULT, now() + 3_000_000_000);
        assert!(driver::grant(d, Device::Virtio0) == Err(3));
        assert_eq!(inspect::memory().unwrap().free_pages, baseline);
        write(b"net: armed fault + reset + reclaim OK\n");
    }
    let before = inspect::irq(cpu as u64, 48).unwrap().count;
    let stack = launch(1, None, b"/sbin/netd", test);
    let nic = launch(cpu, Some(stack), DRIVER, test);
    let app = launch(1, Some(stack), b"/sbin/udpd", test);
    let mut second = (test != 0).then(|| launch(1, Some(stack), b"/sbin/udpd", 5));
    driver::grant(nic, Device::Virtio0).unwrap();
    assert!(driver::grant(stack, Device::Virtio0) == Err(2));
    send(stack, nic).unwrap();
    if test != 0 {
        // Held recipient: full mailbox must not leave a stray SHM grant.
        let page = tempori::shm::create(1).unwrap();
        let access = tempori::shm::Access::Read;
        assert_eq!(page.send_to(stack, access), Err(2));
        page.grant(stack, access).unwrap();
        page.close().unwrap();
    }
    resume(stack).unwrap();
    send_until(stack, app, now() + 2_000_000_000).unwrap();
    let mut helpers = [0; 2];
    if let Some(p) = second {
        let link = launch(cpu, Some(stack), b"/sbin/netinit", 55);
        let d = launch(1, Some(stack), b"/sbin/dhcpd", 0);
        helpers = [link, d];
        netctl::attach(stack, true, link, p, d).unwrap();
        for q in [p, d, link] {
            resume(q).unwrap();
        }
        assert_eq!(recv(link, now() + 6_000_000_000), Ok(1));
        let query = |op: u64| netctl::request(stack, op << 56 | 1 << 48, &[]).unwrap();
        assert_eq!(query(20), 3);
        assert_eq!(query(21), 23 << 32 | 0x0a5a000f);
        assert_eq!(query(22), 0x0a5a0101);
        send(link, 1).unwrap();
        assert_eq!(recv(link, now() + 2_000_000_000), Ok(2));
        assert_eq!(query(21), 0);
        assert_eq!(query(22), 0);
        assert_eq!(recv(p, now() + 1_000_000_000), Ok(1));
        kill(p).unwrap();
        finish(p, KILLED, now() + 2_000_000_000);
        assert_eq!(netctl::request(stack, 11 << 56, &[p]), Ok(0));
        let fresh = launch(1, Some(stack), b"/sbin/udpd", 5);
        assert_ne!(fresh, p);
        assert_eq!(netctl::request(stack, 12 << 56, &[fresh]), Ok(0));
        resume(fresh).unwrap();
        assert_eq!(recv(fresh, now() + 1_000_000_000), Ok(1));
        assert_ne!(netctl::request(stack, 11 << 56, &[p]).unwrap(), 0);
        second = Some(fresh);
        write(b"net: DHCP renew/rebind OK\n");
        write(b"net: dual link DHCP install and withdraw OK\n");
    }
    resume(app).unwrap();
    resume(nic).unwrap();
    finish(
        nic,
        0,
        if test != 0 {
            now() + 15_000_000_000
        } else {
            u64::MAX
        },
    );
    if let Some(p) = second {
        for q in helpers {
            kill(q).unwrap();
            finish(q, KILLED, now() + 2_000_000_000)
        }
        kill(p).unwrap();
        finish(p, KILLED, now() + 2_000_000_000);
    }
    kill(app).unwrap();
    finish(app, KILLED, now() + 2_000_000_000);
    signal(stack, 1).unwrap();
    finish(stack, 0, now() + 2_000_000_000);
    assert!(inspect::irq(cpu as u64, 48).unwrap().count > before);
    for id in 0..sys.cpus {
        if id != cpu as u64 && sys.role(id) != Some(inspect::Role::Bare) {
            assert_eq!(inspect::irq(id, 48).unwrap().count, 0);
        }
    }
    assert_eq!(inspect::memory().unwrap().free_pages, baseline);
    write(b"net: IRQ48 + six EL0 processes + page balance OK\n");
    exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(142)
}
