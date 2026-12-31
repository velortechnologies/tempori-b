//! Native EL1 ABI. SVC #0 remains reserved for future Linux compatibility.
use core::arch::asm;
use kernel::ipc::{IpcError, Message, TaskId};

use crate::sysno::native::Selector;
pub use crate::sysno::native::{POLL, RECV, SEND, SLEEP, YIELD};

/// SVC immediate. It is not a selector.
pub const GATE: u64 = 26;
pub const ENOSYS: u64 = (-38i64) as u64;

// No nomem: SEND reads the message, RECV writes it. Keep raw pointers private.
#[inline(always)]
unsafe fn invoke(op: Selector, mut x0: u64, x1: u64) -> u64 {
    unsafe {
        asm!("svc #{gate}", gate = const GATE, in("x8") op as u64, inlateout("x0") x0, in("x1") x1);
    }
    x0
}
#[inline]
pub fn yield_cpu() {
    unsafe {
        invoke(Selector::YIELD, 0, 0);
    }
}
#[inline]
pub fn sleep_until(deadline: u64) {
    unsafe {
        invoke(Selector::SLEEP, deadline, 0);
    }
}
#[inline]
pub fn poll() {
    unsafe {
        invoke(Selector::POLL, 0, 0);
    }
}
#[inline]
pub fn ipc_user_send(msg: &Message) -> Result<(), IpcError> {
    IpcError::from_syscall_u64(unsafe {
        invoke(Selector::SEND, core::ptr::from_ref(msg) as u64, 0)
    })
}
#[inline]
pub fn ipc_user_recv(out: &mut Message, from: TaskId) -> Result<(), IpcError> {
    IpcError::from_syscall_u64(unsafe {
        invoke(
            Selector::RECV,
            core::ptr::from_mut(out) as u64,
            u64::from(from.raw()),
        )
    })
}

#[cfg(all(
    any(board = "qemu_virt", board = "rpi4", board = "rpi_zero2w"),
    feature = "smp"
))]
pub mod mail {
    use super::{Selector, invoke};
    pub use crate::sysno::native::{
        MAIL_RECV as RECV, MAIL_SEND as SEND, MAIL_WAIT as WAIT, MAIL_WAIT_TASK as WAIT_TASK,
    };
    use kernel::{ipc::IpcError, mail::Packet};
    pub fn wait_task(source: kernel::ipc::TaskId, deadline: u64) {
        unsafe {
            invoke(Selector::MAIL_WAIT_TASK, u64::from(source.raw()), deadline);
        }
    }
    pub fn send(cpu: usize, p: &Packet) -> Result<(), IpcError> {
        IpcError::from_syscall_u64(unsafe {
            invoke(
                Selector::MAIL_SEND,
                cpu as u64,
                core::ptr::from_ref(p) as u64,
            )
        })
    }
    pub fn recv(cpu: usize, p: &mut Packet) -> Result<(), IpcError> {
        IpcError::from_syscall_u64(unsafe {
            invoke(
                Selector::MAIL_RECV,
                cpu as u64,
                core::ptr::from_mut(p) as u64,
            )
        })
    }
    pub fn wait() {
        unsafe {
            invoke(Selector::MAIL_WAIT, 0, 0);
        }
    }
}
