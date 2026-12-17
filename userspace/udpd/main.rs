#![no_std]
#![no_main]
use tempori::{exit,process::now,socket::{UdpSocket,HOST,PORT,MAX},write};
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(args:*const u64)->!{
    let test=unsafe{args.read_unaligned()}!=0;
    let stack=unsafe{args.add(1).read_unaligned()};
    let mut socket=unsafe{UdpSocket::bind(stack,PORT,u64::MAX)}.unwrap();
    let mut buf=[0;MAX];
    if test{
        assert_eq!(socket.recv_from(&mut buf,now()+1_000_000),Err(6));
        assert_eq!(socket.send_to(b"pi",([10,0,2,3],9000)),Err(8));
        assert_eq!(socket.send_to(&[0;MAX+1],(HOST,9000)),Err(3));
        socket.send_to(b"pi",(HOST,9000)).unwrap();
        write(b"udpd: SDK timeout + TX OK\n");
    }
    loop{
        let (n,from)=socket.recv_from(&mut buf,u64::MAX).unwrap();
        match socket.send_to(&buf[..n],from){Ok(_)|Err(2)=>(),_=>exit(149)}
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo)->!{exit(148)}
