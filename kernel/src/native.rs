//! Native EL1 ABI. SVC #0 remains reserved for future Linux compatibility.
use core::arch::asm;
use kernel::ipc::{IpcError, Message, TaskId};

pub const GATE: u64 = 26;
pub const YIELD: u64 = 0;
pub const SLEEP: u64 = 1;
pub const POLL: u64 = 2;
pub const SEND: u64 = 3;
pub const RECV: u64 = 4;
pub const ENOSYS: u64 = (-38i64) as u64;

// No nomem: SEND reads the message, RECV writes it. Keep raw pointers private.
#[inline(always)]
unsafe fn invoke(op: u64, mut x0: u64, x1: u64) -> u64 {
    unsafe {
        asm!("svc #{gate}", gate = const GATE, in("x8") op, inlateout("x0") x0, in("x1") x1);
    }
    x0
}
#[inline]
pub fn yield_cpu() {
    unsafe {
        invoke(YIELD, 0, 0);
    }
}
#[inline]
pub fn sleep_until(deadline: u64) {
    unsafe {
        invoke(SLEEP, deadline, 0);
    }
}
#[inline]
pub fn poll() {
    unsafe {
        invoke(POLL, 0, 0);
    }
}
#[inline]
pub fn ipc_user_send(msg: &Message) -> Result<(), IpcError> {
    IpcError::from_syscall_u64(unsafe { invoke(SEND, core::ptr::from_ref(msg) as u64, 0) })
}
#[inline]
pub fn ipc_user_recv(out: &mut Message, from: TaskId) -> Result<(), IpcError> {
    IpcError::from_syscall_u64(unsafe {
        invoke(RECV, core::ptr::from_mut(out) as u64, u64::from(from.raw()))
    })
}

#[cfg(all(
    any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
    feature = "smp"
))]
pub mod mail {
    use super::invoke;
    use kernel::{ipc::IpcError, mail::Packet};
    pub const SEND: u64 = 12;
    pub const RECV: u64 = 13;
    pub const WAIT: u64 = 14;
    pub const WAIT_TASK: u64 = 15;
    pub fn wait_task(source: kernel::ipc::TaskId, deadline: u64) {
        unsafe {
            invoke(WAIT_TASK, u64::from(source.raw()), deadline);
        }
    }
    pub fn send(cpu: usize, p: &Packet) -> Result<(), IpcError> {
        IpcError::from_syscall_u64(unsafe {
            invoke(SEND, cpu as u64, core::ptr::from_ref(p) as u64)
        })
    }
    pub fn recv(cpu: usize, p: &mut Packet) -> Result<(), IpcError> {
        IpcError::from_syscall_u64(unsafe {
            invoke(RECV, cpu as u64, core::ptr::from_mut(p) as u64)
        })
    }
    pub fn wait() {
        unsafe {
            invoke(WAIT, 0, 0);
        }
    }
}
