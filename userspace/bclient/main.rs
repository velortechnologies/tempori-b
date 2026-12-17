#![no_std]
#![no_main]
use tempori::{exit,bare::Client,process::now};
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(args:*const u64)->!{
 let v=unsafe{args.read_unaligned()};
 if v==0{assert!(matches!(Client::attach(3),Err(8)));exit(0)}
 let mut c=Client::attach(3).unwrap();
 assert!(matches!(Client::attach(3),Err(2)));
 let h=c.heartbeat();
 c.set_mailbox(123);c.try_send(0,v).unwrap();
 let end=now()+1_000_000_000;
 loop{
 if let Some(event)=c.try_recv(1){
 assert_eq!(event,v^123);assert_eq!(c.snapshot(),Some([v;8]));assert_ne!(h,c.heartbeat());exit(0)
 }
 assert!(now()<end);
 }
}
#[panic_handler]fn panic(_: &core::panic::PanicInfo)->!{exit(11)}
