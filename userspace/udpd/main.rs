#![no_std]
#![no_main]
use tempori::bpoll::*;
use tempori::{
    exit,
    process::now,
    socket::{HOST, MAX, PORT, UdpSocket},
    write,
};
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(args: *const u64) -> ! {
    let mode = unsafe { args.read_unaligned() };
    let test = mode == 1;
    let stack = unsafe { args.add(1).read_unaligned() };
    let mut socket = unsafe {
        UdpSocket::bind(
            stack,
            if mode == 4 {
                17026
            } else if mode == 5 {
                18026
            } else {
                PORT
            },
            u64::MAX,
        )
    }
    .unwrap();
    let mut extra = if test {
        assert!(matches!(socket.bind_more(PORT), Err(2)));
        assert!(matches!(socket.bind_more(18026), Err(2)));
        let mut old = socket.bind_more(0).unwrap();
        assert_eq!(old.local_port(), 49152);
        let stale = old.fd().unwrap();
        old.close().unwrap();
        let second = old.bind_more(49152).unwrap();
        let check = Bpoll::new().unwrap();
        check.register(stale, Token(0), READABLE).unwrap();
        let mut events = [Event::default()];
        assert_eq!(check.wait(&mut events, 0), Ok(1));
        assert_eq!(events[0].flags, HANGUP | ERROR);
        stale.close().unwrap();
        check.close().unwrap();
        assert_eq!(old.close(), Err(8));
        assert_eq!(old.try_recv_from(&mut [0; 1]), Err(8));
        assert_eq!(old.bind_addr([0; 4]), Err(8));
        assert_eq!(old.send_to(b"old", (HOST, 9000)), Err(8));
        assert_eq!(UdpSocket::poll(&[&old, &second], 0), Err(8));
        assert_eq!(second.local_port(), 49152);
        Some(second)
    } else {
        None
    };
    #[cfg(tcp_test)]
    let demo = if mode == 3 {
        Some(tcp_test::Demo::new(socket.tcp()))
    } else {
        None
    };
    // A replacement client must be able to claim the dead client's port.
    if mode == 5 {
        let abandoned = socket.tcp().bind(([0; 4], 18802)).unwrap();
        abandoned.listen().unwrap();
    }
    let mut image = None;
    let mut buf = [0; MAX];
    if mode == 3 || mode == 5 {
        tempori::dynamic::send(0, 1).unwrap();
    }
    if test {
        assert_eq!(socket.recv_from(&mut buf, now() + 1_000_000), Err(6));
        assert_eq!(socket.send_to(b"pi", ([224, 0, 3, 3], 9000)), Err(8));
        assert_eq!(socket.send_to(&[0; MAX + 1], (HOST, 9000)), Err(3));
        socket.send_to(b"pi", (HOST, 9000)).unwrap();
        let end = now() + 1_000_000_000;
        loop {
            match socket.send_to(b"second", ([10, 0, 2, 33], 9011)) {
                Ok(6) => break,
                Err(2) if now() < end => tempori::dynamic::sleep_until(now() + 100_000),
                _ => exit(150),
            }
        }
        write(b"udpd: SDK timeout + TX OK\n");
    }
    let poll = Bpoll::new().unwrap();
    poll.register(socket.fd().unwrap(), Token(0), READABLE)
        .unwrap();
    if let Some(other) = &extra {
        poll.register(other.fd().unwrap(), Token(1), READABLE)
            .unwrap();
    }
    #[cfg(tcp_test)]
    if let Some(mut demo) = demo {
        demo.run();
    }
    let mut batch = [Event::default(); 2];
    let mut left = 0;
    loop {
        if left == 0 {
            left = poll.wait(&mut batch, u64::MAX).unwrap()
        }
        left -= 1;
        if batch[left].flags != READABLE {
            exit(151)
        }
        let active = if batch[left].token == Token(1) {
            extra.as_mut().unwrap()
        } else {
            &mut socket
        };
        let (n, from) = active.try_recv_from(&mut buf).unwrap();
        if matches!(from.1, 7 | 7007 | 7026 | 17026 | 18026) {
            continue;
        }
        let n = if mode == 4 && matches!(&buf[..n], b"enc" | b"enc\n" | b"enc\r\n") {
            if image.is_none()
                && let Ok(t) = tempori::dynamic::recv(0, 0)
                && let Ok(h) = tempori::shm::Handle::from_token(t)
                && h.pages() == Ok(1)
            {
                image = h.map(tempori::shm::Access::Read).ok();
            }
            sample(image, &mut buf)
        } else {
            n
        };
        match active.send_to(&buf[..n], from) {
            Ok(_) | Err(2) => (),
            _ => exit(149),
        }
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(148)
}

fn sample(image: Option<*mut u8>, buf: &mut [u8]) -> usize {
    use core::{
        fmt::Write,
        sync::atomic::{AtomicU64, Ordering::SeqCst},
    };
    let mut w = tempori::net::Text(buf, 0);
    if let Some(p) = image {
        let a = unsafe { &*p.cast::<[AtomicU64; 6]>() };
        let [s, t, x, y, z, n] = core::array::from_fn(|i| a[i].load(SeqCst));
        if s != 0 && s % 2 == 0 && s == a[0].load(SeqCst) && now().wrapping_sub(t) < 250_000_000 {
            let _ = writeln!(
                w,
                "seq={} raw1={} raw2={} status={:08x}/{:08x} bytes={}",
                s / 2,
                x as i64,
                y as i64,
                z as u32,
                z >> 32,
                n
            );
            return w.1;
        }
    }
    let _ = writeln!(w, "unavailable");
    w.1
}

#[cfg(tcp_test)]
mod tcp_test;
