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
    loop {
        let cmd = recv(peer, u64::MAX)?;
        let mut ack = 0;
        if cmd == lease::RESET {
            offer = None;
            tries = 0;
            next = 0;
            x = (now() as u32).to_be_bytes()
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
                        if o.server == a.server
                            && o.ip == a.ip
                            && o.mask != [0; 4]
                            && lease::unpack(lease::pack(o.ip, o.seconds)).is_some() =>
                    {
                        unsafe {
                            core::ptr::copy_nonoverlapping(o.mask.as_ptr(), p.add(8), 4);
                            core::ptr::copy_nonoverlapping(o.gateway.as_ptr(), p.add(12), 4)
                        };
                        ack = lease::pack(o.ip, o.seconds);
                        next = u64::MAX;
                        write(b"dhcpd: ACK\n");
                    }
                    (6, Some(a)) if o.server == a.server => {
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
