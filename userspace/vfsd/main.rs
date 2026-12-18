#![no_std]
#![no_main]
use core::{
    arch::asm,
    sync::atomic::{AtomicU8, Ordering::*},
};
use tempori::{exit, raw_dir, raw_read, write};
mod devfs;
mod procfs;
#[path = "../sysfs.rs"]
mod sysfs;
#[path = "../../abi/syscalls.rs"]
mod sysno;

trait Backend {
    fn list(&self, path: &[u8], index: u64, out: &mut [u8]) -> i64;
    fn read(&self, path: &[u8], offset: u64, out: &mut [u8]) -> i64;
}
fn metric_call(key: u64, id: u64) -> i64 {
    let mut v = key;
    unsafe {
        asm!("svc #26",in("x8")sysno::boot::Selector::SHELL_METRIC as u64,inlateout("x0")v,inlateout("x1")id=>_)
    }
    v as i64
}
static MOUNTS: AtomicU8 = AtomicU8::new(0);
const DEV: u8 = 4;
const SYS: u8 = 1;
const PROC: u8 = 2;
fn mount(bit: u8) {
    if MOUNTS.fetch_or(bit, AcqRel) & bit != 0 {
        exit(1)
    }
}
fn run(fs: &dyn Backend, p: &[u8], list: bool, i: u64, out: &mut [u8]) -> i64 {
    if list {
        fs.list(p, i, out)
    } else {
        fs.read(p, i, out)
    }
}
fn route(p: &[u8], list: bool, i: u64, out: &mut [u8], caller: u64) -> i64 {
    if !p.starts_with(b"/")
        || p.contains(&0)
        || p.split(|&v| v == b'/').any(|s| s == b"." || s == b"..")
    {
        return -2;
    }
    let mask = MOUNTS.load(Acquire);
    if mask != (SYS | PROC | DEV) {
        return -5;
    }
    if p == b"/" && list {
        if i == 0 {
            return entry(b"bird", true, out);
        }
        return raw_dir(p, i - 1, out);
    }
    if p == b"/dev" || p.starts_with(b"/dev/") {
        return run(
            &devfs::EthercatOnly,
            if p.len() == 4 { b"/" } else { &p[4..] },
            list,
            i,
            out,
        );
    }
    if p == b"/bird" {
        if !list {
            return -21;
        }
        return match i {
            0 => entry(b"sys", true, out),
            1 => entry(b"proc", true, out),
            2 => entry(b"dev", true, out),
            _ => 0,
        };
    }
    if let Some(sub) = p.strip_prefix(b"/bird/") {
        let at = sub.iter().position(|&b| b == b'/').unwrap_or(sub.len());
        let (name, rest) = sub.split_at(at);
        let tail = if rest.is_empty() { b"/" as &[u8] } else { rest };
        return match name {
            b"dev" => run(&devfs::Dev, tail, list, i, out),
            b"sys" => run(&sysfs::Sys, tail, list, i, out),
            b"proc" => run(&procfs::Proc(caller), tail, list, i, out),
            _ => -2,
        };
    }
    if list {
        raw_dir(p, i, out)
    } else {
        raw_read(p, i, out)
    }
}
fn entry(name: &[u8], dir: bool, out: &mut [u8]) -> i64 {
    if out.len() < name.len() {
        return -34;
    }
    out[..name.len()].copy_from_slice(name);
    name.len() as i64 + if dir { 65536 } else { 0 }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(block: *mut u8) -> ! {
    let [op, len, index, cap, caller, _] =
        unsafe { block.add(256).cast::<[u64; 6]>().read_unaligned() };
    if !matches!(
        op,
        0 | sysno::VFS_READ_DIR | sysno::VFS_READ | sysno::VFS_READLINK
    ) || len > 255
        || cap > 256
    {
        exit(2)
    }
    let result = if op == 0 {
        mount(SYS);
        mount(PROC);
        mount(DEV);
        write(b"vfsd: /bird/sys + /bird/proc + /bird/dev mounted\n");
        0
    } else {
        let mut path = [0u8; 256];
        unsafe { core::ptr::copy_nonoverlapping(block, path.as_mut_ptr(), 256) }
        let out = unsafe { core::slice::from_raw_parts_mut(block, cap as usize) };
        let p = &path[..len as usize];
        if op == sysno::VFS_READLINK {
            match p.strip_prefix(b"/bird/proc") {
                Some(tail) => procfs::Proc(caller).link(tail, out),
                None => -22,
            }
        } else {
            route(p, op == sysno::VFS_READ_DIR, index, out, caller)
        }
    };
    unsafe { asm!("svc #26",in("x8")sysno::Selector::VFS_REPLY as u64,inlateout("x0")result=>_) };
    exit(2)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(1)
}
