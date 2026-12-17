#![no_std]
#![no_main]
use tempori::{bare,exit,dynamic::*,process::*,write};
#[unsafe(no_mangle)]
pub extern "C" fn _start()->!{
 for v in 0..=2{
 let p=Launch{cpu:1,priority:12,policy:Policy::Fifo,held:true,peer:None}.spawn(b"/sbin/bclient",v).unwrap();
 if v!=0{bare::grant(3,p).unwrap();assert_eq!(bare::grant(3,p),Err(2))}
 resume(p).unwrap();
 assert_eq!(wait(p,now()+3_000_000_000),Ok(0));
 assert_eq!(bare::grant(3,p),Err(3));
 }
 write(b"bare: denied + restart + image + heartbeat OK\n");exit(0)
}
#[panic_handler]fn panic(_: &core::panic::PanicInfo)->!{exit(12)}
