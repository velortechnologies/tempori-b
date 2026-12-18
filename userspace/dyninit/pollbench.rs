use super::*;
use tempori::{bpoll::*, thread::Builder};
const N: usize = 256;
fn decimal(mut value: u64) {
    let mut d = [0u8; 20];
    let mut k = d.len();
    loop {
        k -= 1;
        d[k] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    write(&d[k..])
}
fn report(name: &[u8], v: &mut [u64; N]) {
    v.sort_unstable();
    write(b"bpoll ns ");
    write(name);
    for k in [127, 253, 255] {
        write(b" ");
        decimal(v[k])
    }
    write(b"\n")
}
pub fn run() {
    let p = Bpoll::new().unwrap();
    let mut batch = [Event::default(); CAPACITY];
    let f = Fd::event(0).unwrap();
    let (r, w) = Fd::pipe().unwrap();
    assert_eq!(p.register(p.fd(), Token(0), READABLE), Err(3));
    p.register(f, Token(1), READABLE).unwrap();
    assert_eq!(p.register(f, Token(2), READABLE), Err(2));
    p.register(r, Token(2), READABLE).unwrap();
    f.write(7).unwrap();
    w.write(42).unwrap();
    assert_eq!(w.write(1), Err(2));
    assert_eq!(p.wait(&mut batch, 0), Ok(2));
    assert_eq!(p.wait(&mut batch, 0), Ok(2));
    assert_eq!(batch[0].token, Token(1));
    assert_eq!(batch[1].token, Token(2));
    for expected in [1, 2, 1, 2] {
        assert_eq!(p.wait(&mut batch[..1], 0), Ok(1));
        assert_eq!(batch[0].token, Token(expected));
    }
    assert_eq!(f.read(), Ok(7));
    assert_eq!(r.read(), Ok(42));
    w.close().unwrap();
    assert_eq!(p.wait(&mut batch, 0), Ok(1));
    assert_eq!(batch[0].flags, HANGUP);
    r.close().unwrap();
    let t = Fd::timer(now() + 2_000_000).unwrap();
    assert_eq!(r.read(), Err(3));
    p.register(t, Token(9), READABLE).unwrap();
    assert_eq!(p.wait(&mut batch, limit()), Ok(1));
    assert_eq!(batch[0].token, Token(9));
    t.read().unwrap();
    p.unregister(t).unwrap();
    t.close().unwrap();
    let deadline = now() + 1_000_000;
    assert_eq!(p.wait(&mut batch, deadline), Ok(0));
    assert!(now() >= deadline);
    let mut full = [None; CAPACITY - 2];
    for a in &mut full {
        *a = Some(Fd::event(0).unwrap())
    }
    assert_eq!(Fd::event(0), Err(2));
    for a in full.into_iter().flatten() {
        a.close().unwrap()
    }
    write(b"bpoll: level, batch, pipe, timer, timeout, reuse, capacity OK\n");
    let mut times = [0; N];
    for pass in 0..2 {
        if pass == 1 {
            p.modify(f, Token(7), READABLE).unwrap();
            f.write(1).unwrap()
        }
        for v in &mut times {
            let start = now();
            let n = p.wait(&mut batch, 0).unwrap();
            *v = now() - start;
            assert_eq!(n, pass);
        }
        report(if pass == 0 { b"empty" } else { b"ready" }, &mut times);
    }
    assert_eq!(batch[0].token, Token(7));
    f.read().unwrap();
    let worker = Builder::new()
        .cpu(2)
        .priority(12)
        .stack_size(16384)
        .spawn(move || {
            for _ in 0..N {
                wait_signal(1, limit()).unwrap();
                sleep_until(now() + 250_000);
                f.write(now()).unwrap();
            }
            42u32
        })
        .unwrap();
    for v in &mut times {
        signal(worker.id(), 1).unwrap();
        assert_eq!(p.wait(&mut batch, limit()), Ok(1));
        let end = now();
        *v = end - f.read().unwrap();
    }
    assert_eq!(worker.join(), Ok(42));
    report(b"cross-cpu", &mut times);
    f.close().unwrap();
    let child = plan(2, 1, Policy::Fifo).spawn(CHILD, 27).unwrap();
    let ipc = Fd::ipc(child).unwrap();
    p.register(ipc, Token(11), READABLE).unwrap();
    assert_eq!(p.wait(&mut batch, limit()), Ok(1));
    assert_eq!(recv(child, limit()), Ok(27));
    signal(child, 1).unwrap();
    join(child, 27);
    assert_eq!(p.wait(&mut batch, limit()), Ok(1));
    assert_eq!(batch[0].flags, HANGUP);
    ipc.close().unwrap();
    let closing = p.fd();
    let closer = Builder::new()
        .cpu(2)
        .priority(12)
        .stack_size(16384)
        .spawn(move || {
            sleep_until(now() + 1_000_000);
            closing.close().unwrap();
            12u32
        })
        .unwrap();
    assert_eq!(p.wait(&mut batch, limit()), Err(3));
    assert_eq!(closer.join(), Ok(12));
    write(b"bpoll: cross-cpu, IPC, HUP OK\n");
}
