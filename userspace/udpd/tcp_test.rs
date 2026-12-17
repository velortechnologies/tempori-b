// Built only for the isolated peer harness.
use tempori::{bpoll::*, process::now, tcp::*};
pub struct Demo {
    client: TcpClient,
    listener: TcpSocket,
}
fn end() -> u64 {
    now() + 8_000_000_000
}
impl Demo {
    pub fn new(client: TcpClient) -> Self {
        let listener = client.bind(([0; 4], 8800)).unwrap();
        listener.listen().unwrap();
        assert!(matches!(client.bind(([0; 4], 8800)), Err(2)));
        assert!(matches!(listener.accept(), Err(2)));
        let mut held: [Option<TcpSocket>; 7] =
            core::array::from_fn(|_| Some(client.bind(([0; 4], 0)).unwrap()));
        assert!(matches!(client.bind(([0; 4], 0)), Err(2)));
        let old = held[0].take().unwrap();
        let stale = old.fd();
        let addr = old.local_addr().unwrap();
        old.close().unwrap();
        let fresh = client.bind(addr).unwrap();
        assert_ne!(fresh.fd(), stale);
        assert_eq!(stale.close(), Err(3));
        fresh.close().unwrap();
        for s in held.into_iter().flatten() {
            s.close().unwrap()
        }
        Self { client, listener }
    }
    pub fn run(&mut self) {
        let p = Bpoll::new().unwrap();
        p.register(self.listener.fd(), Token(1), READABLE).unwrap();
        let mut batch = [Event::default(); 2];
        let mut take = || {
            assert_eq!(p.wait(&mut batch, end()), Ok(1));
            self.listener.accept().unwrap()
        };
        let a = take();
        let b = take();
        assert_eq!(a.peer_addr().unwrap().1, 43101);
        assert_eq!(b.peer_addr().unwrap().1, 43102);
        assert_eq!(a.local_addr().unwrap().1, 8800);
        assert_eq!(a.poll(READABLE, now() + 500_000), Ok(0));
        let mut buf = [0; 64];
        assert_eq!(a.recv(&mut buf), Err(2));
        for sock in [&b, &a] {
            assert_eq!(sock.poll(READABLE, end()), Ok(READABLE));
            let n = sock.recv(&mut buf).unwrap();
            assert_eq!(sock.send(&buf[..n]), Ok(n));
        }
        a.shutdown().unwrap();
        assert_eq!(a.send(b"x"), Err(7));
        assert_ne!(a.poll(READABLE, end()).unwrap() & READABLE, 0);
        assert_eq!(a.recv(&mut buf), Ok(4));
        assert_eq!(&buf[..4], b"tail");
        assert_eq!(a.recv(&mut buf), Ok(0));
        a.close().unwrap();
        assert_eq!(b.poll(READABLE, end()), Ok(READABLE));
        let n = b.recv(&mut buf).unwrap();
        assert_eq!(b.send(&buf[..n]), Ok(n));
        b.close().unwrap();
        let active = self.client.bind(([0; 4], 0)).unwrap();
        active.connect(([10, 0, 2, 2], 8801)).unwrap();
        assert_eq!(active.poll(WRITABLE, end()), Ok(WRITABLE));
        assert_eq!(active.send(b"outgoing"), Ok(8));
        assert!(active.poll(READABLE, end()).unwrap() & READABLE != 0);
        assert_eq!(active.recv(&mut buf), Ok(2));
        assert_eq!(&buf[..2], b"ok");
        active.close().unwrap();
        p.close().unwrap();
        let bad = self.client.bind(([0; 4], 0)).unwrap();
        bad.connect(([10, 0, 2, 2], 8804)).unwrap();
        assert_eq!(bad.poll(WRITABLE, end()), Ok(ERROR | HANGUP));
        assert_eq!(bad.recv(&mut buf), Err(9));
        bad.close().unwrap();
        let silent = self.client.bind(([0; 4], 0)).unwrap();
        silent.connect(([10, 0, 2, 2], 8805)).unwrap();
        assert_eq!(silent.poll(WRITABLE, end()), Ok(ERROR | HANGUP));
        silent.close().unwrap();
        let last = self.client.bind(([0; 4], 8802)).unwrap();
        last.listen().unwrap();
    }
}
