#![no_std]
#![no_main]
mod ether;
mod neighbor;
mod wireless;
use tempori::{
    dynamic::*,
    exit,
    link::{HEAD, Link, MAX},
    process::*,
    shm::{Access, Handle},
    virtio::Transport,
    write,
};
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(args: *const u64) -> ! {
    let mode = unsafe { args.read_unaligned() };
    let test = mode == 1;
    let peer = recv(0, u64::MAX).unwrap();
    if mode == 4 {
        exit(wireless::run(peer).err().unwrap_or(0))
    }
    let app = recv(0, u64::MAX).unwrap();
    if test {
        assert_eq!(wait_any([None, None], 0, Interrupt::Virtio, 0), Err(8));
        assert_eq!(
            wait_any([Some(peer), Some(peer)], 0, Interrupt::None, 0),
            Err(3)
        );
        assert_eq!(
            wait_any([None, None], 4, Interrupt::None, now() + 100_000),
            Err(6)
        );
    }
    let mut endpoint = tempori::socket::Server::grant(app, ether::IP).unwrap();
    let pool = Handle::from_token(recv(peer, u64::MAX).unwrap()).unwrap();
    #[cfg(not(pi_lab))]
    assert!(Transport::bind(pool, pool).err() == Some(8));
    let p = pool.map(Access::ReadWrite).unwrap();
    let link = unsafe { Link::new(p) };
    let mut mac = [0; 6];
    unsafe { core::ptr::copy_nonoverlapping(p.add(1024), mac.as_mut_ptr(), 6) }
    let mut iface = ether::Interface { mac, gateway: None };
    let frame = |id| unsafe { core::slice::from_raw_parts_mut(link.slot(true, id).add(HEAD), MAX) };
    let n = iface.request(frame(0));
    link.push(true, 0, n).unwrap();
    send(peer, 1).unwrap();
    if mode == 3 {
        send(0, 1).unwrap();
    }
    let mut replies = 0;
    let mut neigh = neighbor::Neighbor::default();
    loop {
        let bits = match wait_any(
            [Some(peer), Some(app)],
            0,
            Interrupt::None,
            neigh.deadline(),
        ) {
            Err(6) => {
                endpoint.discard();
                neigh = neighbor::Neighbor::default();
                continue;
            }
            b => b.unwrap(),
        };
        if bits & CLOSED != 0 {
            exit(1)
        }
        if bits & SECOND != 0 {
            let _ = recv(app, 0);
            if iface.gateway.is_some() {
                signal(peer, 2).unwrap()
            }
        }
        if bits & FIRST == 0 {
            continue;
        }
        let event = recv(peer, 0).unwrap();
        let (id, size) = if event == 3 {
            let n = neigh.tx(&mut endpoint, ether::IP, mac, frame(0));
            (0, n)
        } else {
            assert_eq!(event, 1);
            let (id, len) = link.pop(false).unwrap();
            let data = unsafe { core::slice::from_raw_parts(link.slot(false, id).add(HEAD), len) };
            let prev = iface.gateway;
            if neigh.reply(ether::IP, mac, data) {
                signal(peer, 2).unwrap()
            }
            let size = iface.dispatch(data, frame(id), |ip, port, dst, body| {
                if endpoint.deliver(dst, (ip, port), body).is_ok() {
                    neigh.learn(ip, data[6..12].try_into().unwrap())
                }
            });
            if iface.gateway != prev {
                if let Some(gw) = iface.gateway {
                    neigh.learn(ether::GATEWAY, gw)
                }
                if mode != 3 {
                    write(b"netd: gateway ARP learned\n");
                }
                signal(peer, 2).unwrap()
            }
            (id, size)
        };
        link.push(true, id, size).unwrap();
        if size != 0 {
            replies += 1
        }
        if test && replies == 115 {
            assert!(iface.gateway.is_some());
            send(peer, 2).unwrap();
            wait_signal(1, u64::MAX).unwrap();
            exit(0)
        }
        send(peer, 1).unwrap();
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(143)
}
