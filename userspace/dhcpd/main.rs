#![no_std]
#![no_main]
mod dhcp;
#[path = "../lease.rs"]
mod lease;
use tempori::{
    dynamic::{recv, send},
    exit,
    process::now,
    shm::{Access, Handle},
    write,
};
fn run(peer: u64) -> Result<(), u64> {
    let h = Handle::from_token(recv(peer, u64::MAX)?)?;
    if h.pages()? != 1 {
        return Err(3);
    }
    let p = h.map(Access::ReadWrite)?;
    let mut mac = [0; 6];
    unsafe { core::ptr::copy_nonoverlapping(p, mac.as_mut_ptr(), 6) }
    send(peer, lease::READY)?;
    let mut buf = [0; 1514];
    let mut offer: Option<dhcp::Offer> = None;
    let mut x = [0; 4];
    let mut next = 0;
    let mut tries = 0;
    let mut server_mac = [0u8; 6];
    let mut phase = 0;
    loop {
        let cmd = recv(peer, u64::MAX)?;
        let mut ack = 0;
        if cmd == lease::RESET {
            phase = 0;
            offer = None;
            tries = 0;
            next = 0;
            x = (now() as u32).to_be_bytes()
        } else if matches!(cmd, lease::RENEW | lease::REBIND) {
            let a = offer.ok_or(3u64)?;
            if phase == 0 {
                x = (now() as u32).to_be_bytes();
            }
            phase = cmd;
            let n = dhcp::renew(&mut buf, mac, x, a, server_mac, cmd == lease::REBIND);
            unsafe { core::ptr::copy_nonoverlapping(buf.as_ptr(), p.add(lease::FRAME), n) }
            ack = n as u64;
        } else if cmd != 0 {
            if cmd > 1514 {
                return Err(3);
            }
            unsafe {
                core::ptr::copy_nonoverlapping(p.add(lease::FRAME), buf.as_mut_ptr(), cmd as usize)
            }
            if let Some((kind, o)) = dhcp::reply(&buf[..cmd as usize], mac, x) {
                match (kind, offer) {
                    (2, None) if o.ip[0] > 0 && o.ip[0] < 224 => {
                        offer = Some(o);
                        tries = 0;
                        next = 0
                    }
                    (5, Some(a))
                        if (phase == lease::REBIND || o.server == a.server)
                            && o.ip == a.ip
                            && (o.mask != [0; 4] || phase != 0)
                            && matches!(o.server[0],1..=126|128..=223)
                            && buf[6] & 1 == 0
                            && buf[6..12] != [0; 6]
                            && lease::unpack(lease::pack(o.ip, o.seconds)).is_some() =>
                    {
                        let mut o = o;
                        if phase != 0 {
                            if o.mask == [0; 4] {
                                o.mask = a.mask;
                            }
                            if o.gateway == [0; 4] {
                                o.gateway = a.gateway;
                            }
                        }
                        if o.dns == [0; 4] {
                            o.dns = a.dns;
                        }
                        server_mac.copy_from_slice(&buf[6..12]);
                        offer = Some(o);
                        phase = 0;
                        unsafe {
                            let meta = p.add(lease::META);
                            core::ptr::copy_nonoverlapping(o.dns.as_ptr(), meta.add(18), 4);
                            core::ptr::write_unaligned(meta.cast::<u32>(), o.t1);
                            core::ptr::write_unaligned(meta.add(4).cast::<u32>(), o.t2);
                            core::ptr::copy_nonoverlapping(o.server.as_ptr(), meta.add(8), 4);
                            core::ptr::copy_nonoverlapping(server_mac.as_ptr(), meta.add(12), 6);
                            core::ptr::copy_nonoverlapping(o.mask.as_ptr(), p.add(8), 4);
                            core::ptr::copy_nonoverlapping(o.gateway.as_ptr(), p.add(12), 4)
                        };
                        ack = lease::pack(o.ip, o.seconds);
                        next = u64::MAX;
                        write(b"dhcpd: ACK\n");
                    }
                    (6, Some(a)) if (phase == lease::REBIND || o.server == a.server) => {
                        ack = 4096;
                        next = u64::MAX;
                    }
                    _ => {}
                }
            }
        }
        if now() >= next {
            if tries >= 5 {
                offer = None;
                tries = 0;
                x = (now() as u32).to_be_bytes()
            }
            let n = dhcp::request(&mut buf, mac, x, offer);
            unsafe { core::ptr::copy_nonoverlapping(buf.as_ptr(), p.add(lease::FRAME), n) }
            ack = n as u64;
            next = now() + 4_000_000_000;
            tries += 1;
        }
        send(peer, ack)?;
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(args: *const u64) -> ! {
    exit(
        run(unsafe { args.add(1).read_unaligned() })
            .err()
            .unwrap_or(0),
    )
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(227)
}
