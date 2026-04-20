//! Kernel-brokered message IPC (stage 0): one in-flight message per `(sender, receiver)` pair.
//! Owned inline payload only — see `rtos/meetings/ipc-v1` (Tabularium). The Emperor’s broker
//! admits no unsanctioned borrows across the veil.

use core::arch::asm;
use core::mem::size_of;

/// Matches scheduler thread table size (`sched::MAX_THREADS`).
pub const IPC_MAX_TASKS: usize = 4;

/// Only `0` is valid in v1; reserved for future capability bits.
pub const MSG_FLAG_NONE: u64 = 0;

/// Direct message operation (single opcode in v1).
pub const MSG_OP_DIRECT: u8 = 0x12;

/// Logical task / thread id (`0` = kernel / idle in logging convention).
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TaskId(u16);

impl TaskId {
    pub const fn new(raw: u16) -> Option<Self> {
        if (raw as usize) < IPC_MAX_TASKS {
            Some(Self(raw))
        } else {
            None
        }
    }

    #[must_use]
    pub const fn raw(self) -> u16 {
        self.0
    }

    #[must_use]
    pub const fn is_valid(self) -> bool {
        (self.0 as usize) < IPC_MAX_TASKS
    }

    /// # Safety
    /// Caller guarantees `raw < IPC_MAX_TASKS`.
    #[must_use]
    pub const unsafe fn new_unchecked(raw: u16) -> Self {
        Self(raw)
    }
}

/// Fixed-size message stored in the broker slot (fully self-contained).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Message {
    pub flags: u64,
    pub op: u8,
    _pad: u8,
    pub sender: TaskId,
    pub receiver: TaskId,
    pub payload_len: u16,
    pub payload: [u8; 256],
}

const _: () = assert!(size_of::<Message>() == 272);

impl Message {
    #[must_use]
    pub const fn new_zeroed() -> Self {
        Self {
            flags: MSG_FLAG_NONE,
            op: MSG_OP_DIRECT,
            _pad: 0,
            sender: TaskId(0),
            receiver: TaskId(0),
            payload_len: 0,
            payload: [0; 256],
        }
    }

    /// Build a direct message with `flags == 0`, `op == MSG_OP_DIRECT`, and payload copied from `data`.
    pub fn try_build_direct(
        sender: TaskId,
        receiver: TaskId,
        data: &[u8],
    ) -> Result<Self, IpcError> {
        if data.len() > 256 {
            return Err(IpcError::PayloadTooLarge);
        }
        let len = u16::try_from(data.len()).map_err(|_| IpcError::PayloadTooLarge)?;
        let mut m = Self::new_zeroed();
        m.sender = sender;
        m.receiver = receiver;
        m.payload_len = len;
        m.payload[..data.len()].copy_from_slice(data);
        Ok(m)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IpcError {
    UnsupportedFlags,
    UnsupportedOp,
    WrongSender,
    NoSuchTask,
    SlotBusy,
    PayloadTooLarge,
    Empty,
    BadPointer,
}

impl IpcError {
    #[must_use]
    pub fn to_syscall_u64(self) -> u64 {
        match self {
            Self::UnsupportedFlags => 1,
            Self::UnsupportedOp => 2,
            Self::WrongSender => 3,
            Self::NoSuchTask => 4,
            Self::SlotBusy => 5,
            Self::PayloadTooLarge => 6,
            Self::Empty => 7,
            Self::BadPointer => 8,
        }
    }

    pub fn from_syscall_u64(code: u64) -> Result<(), Self> {
        match code {
            0 => Ok(()),
            1 => Err(Self::UnsupportedFlags),
            2 => Err(Self::UnsupportedOp),
            3 => Err(Self::WrongSender),
            4 => Err(Self::NoSuchTask),
            5 => Err(Self::SlotBusy),
            6 => Err(Self::PayloadTooLarge),
            7 => Err(Self::Empty),
            8 => Err(Self::BadPointer),
            _ => Err(Self::BadPointer),
        }
    }
}

#[derive(Clone, Copy)]
enum Slot {
    Empty,
    Full(Message),
}

/// Broker state: `slots[sender][receiver]`.
pub struct IpcBroker {
    slots: [[Slot; IPC_MAX_TASKS]; IPC_MAX_TASKS],
}

impl IpcBroker {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            slots: [[Slot::Empty; IPC_MAX_TASKS]; IPC_MAX_TASKS],
        }
    }

    /// Validation order: `flags`, `op`, `sender == current`, `receiver` exists, slot free, `payload_len`.
    pub fn try_send(&mut self, current: TaskId, req: &Message) -> Result<(), IpcError> {
        if req.flags != MSG_FLAG_NONE {
            return Err(IpcError::UnsupportedFlags);
        }
        if req.op != MSG_OP_DIRECT {
            return Err(IpcError::UnsupportedOp);
        }
        if req.sender != current {
            return Err(IpcError::WrongSender);
        }
        let recv = req.receiver;
        if !recv.is_valid() {
            return Err(IpcError::NoSuchTask);
        }
        let s = usize::from(current.raw());
        let r = usize::from(recv.raw());
        if s >= IPC_MAX_TASKS || r >= IPC_MAX_TASKS {
            return Err(IpcError::NoSuchTask);
        }
        if !matches!(self.slots[s][r], Slot::Empty) {
            return Err(IpcError::SlotBusy);
        }
        if req.payload_len > 256 {
            return Err(IpcError::PayloadTooLarge);
        }
        self.slots[s][r] = Slot::Full(*req);
        Ok(())
    }

    pub fn try_recv(
        &mut self,
        current: TaskId,
        from: TaskId,
        out: &mut Message,
    ) -> Result<(), IpcError> {
        if !from.is_valid() || !current.is_valid() {
            return Err(IpcError::NoSuchTask);
        }
        let s = usize::from(from.raw());
        let r = usize::from(current.raw());
        match self.slots[s][r] {
            Slot::Empty => Err(IpcError::Empty),
            Slot::Full(m) => {
                *out = m;
                self.slots[s][r] = Slot::Empty;
                Ok(())
            }
        }
    }

    pub fn clear_for_task(&mut self, id: TaskId) {
        if !id.is_valid() {
            return;
        }
        let i = usize::from(id.raw());
        for j in 0..IPC_MAX_TASKS {
            self.slots[i][j] = Slot::Empty;
            self.slots[j][i] = Slot::Empty;
        }
    }

    pub fn reset_all(&mut self) {
        *self = Self::new();
    }

    /// Test helper: inspect slot without mutating (host tests only).
    #[cfg(test)]
    pub fn slot_is_empty(&self, sender: TaskId, receiver: TaskId) -> bool {
        let s = usize::from(sender.raw());
        let r = usize::from(receiver.raw());
        matches!(self.slots[s][r], Slot::Empty)
    }
}

#[cfg(not(test))]
static mut GLOBAL_BROKER: IpcBroker = IpcBroker::new();

#[cfg(target_arch = "aarch64")]
#[inline]
#[cfg_attr(test, allow(dead_code))]
fn critical_section<R>(f: impl FnOnce() -> R) -> R {
    let saved: u64;
    unsafe {
        asm!("mrs {0}, DAIF", out(reg) saved, options(nomem, nostack));
        asm!("msr DAIFSet, #2", options(nomem, nostack));
    }
    let out = f();
    unsafe {
        asm!("msr DAIF, {0}", in(reg) saved, options(nomem, nostack));
    }
    out
}

#[cfg(not(target_arch = "aarch64"))]
#[inline]
fn critical_section<R>(f: impl FnOnce() -> R) -> R {
    f()
}

/// # Safety
/// `ptr` must point to a valid, aligned [`Message`] for the duration of the call.
#[cfg(not(test))]
pub unsafe fn syscall_send(current: TaskId, ptr: *const Message) -> u64 {
    if ptr.is_null() || (ptr as usize) % core::mem::align_of::<Message>() != 0 {
        return IpcError::BadPointer.to_syscall_u64();
    }
    critical_section(|| unsafe {
        let broker = core::ptr::addr_of_mut!(GLOBAL_BROKER).as_mut().unwrap();
        let req = ptr.read();
        match broker.try_send(current, &req) {
            Ok(()) => 0,
            Err(e) => e.to_syscall_u64(),
        }
    })
}

/// # Safety
/// `ptr` must point to a valid, aligned [`Message`] for the duration of the call.
#[cfg(not(test))]
pub unsafe fn syscall_recv(current: TaskId, from: TaskId, ptr: *mut Message) -> u64 {
    if ptr.is_null() || (ptr as usize) % core::mem::align_of::<Message>() != 0 {
        return IpcError::BadPointer.to_syscall_u64();
    }
    critical_section(|| unsafe {
        let broker = core::ptr::addr_of_mut!(GLOBAL_BROKER).as_mut().unwrap();
        let mut tmp = Message::new_zeroed();
        match broker.try_recv(current, from, &mut tmp) {
            Ok(()) => {
                ptr.write(tmp);
                0
            }
            Err(e) => e.to_syscall_u64(),
        }
    })
}

#[cfg(not(test))]
pub fn reset_broker_for_boot() {
    critical_section(|| unsafe {
        let broker = core::ptr::addr_of_mut!(GLOBAL_BROKER).as_mut().unwrap();
        broker.reset_all();
    });
}

#[cfg(not(test))]
pub fn clear_broker_for_task(id: TaskId) {
    critical_section(|| unsafe {
        let broker = core::ptr::addr_of_mut!(GLOBAL_BROKER).as_mut().unwrap();
        broker.clear_for_task(id);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u16) -> TaskId {
        TaskId::new(n).unwrap()
    }

    #[test]
    fn send_no_such_task_slot_unchanged() {
        let mut b = IpcBroker::new();
        let bad_recv = unsafe { TaskId::new_unchecked(99) };
        let mut m = Message::new_zeroed();
        m.sender = id(1);
        m.receiver = bad_recv;
        m.payload_len = 1;
        m.payload[0] = 1;
        assert_eq!(b.try_send(id(1), &m), Err(IpcError::NoSuchTask));
        assert!(b.slot_is_empty(id(1), id(2)));
    }

    #[test]
    fn send_unsupported_flags_unchanged() {
        let mut b = IpcBroker::new();
        let mut m = Message::new_zeroed();
        m.flags = 1;
        m.sender = id(1);
        m.receiver = id(2);
        m.payload_len = 0;
        assert_eq!(b.try_send(id(1), &m), Err(IpcError::UnsupportedFlags));
        assert!(b.slot_is_empty(id(1), id(2)));
    }

    #[test]
    fn send_slot_busy_second_fails() {
        let mut b = IpcBroker::new();
        let p = b"ping";
        let m1 = Message::try_build_direct(id(1), id(2), p).unwrap();
        assert!(b.try_send(id(1), &m1).is_ok());
        let m2 = Message::try_build_direct(id(1), id(2), b"pong").unwrap();
        assert_eq!(b.try_send(id(1), &m2), Err(IpcError::SlotBusy));
    }

    #[test]
    fn recv_empty() {
        let mut b = IpcBroker::new();
        let mut out = Message::new_zeroed();
        assert_eq!(b.try_recv(id(2), id(1), &mut out), Err(IpcError::Empty));
    }

    #[test]
    fn recv_clears_slot() {
        let mut b = IpcBroker::new();
        let m1 = Message::try_build_direct(id(1), id(2), b"x").unwrap();
        assert!(b.try_send(id(1), &m1).is_ok());
        let mut out = Message::new_zeroed();
        assert!(b.try_recv(id(2), id(1), &mut out).is_ok());
        assert_eq!(out.payload_len, 1);
        assert_eq!(out.payload[0], b'x');
        assert!(b.slot_is_empty(id(1), id(2)));
        assert_eq!(b.try_recv(id(2), id(1), &mut out), Err(IpcError::Empty));
    }

    #[test]
    fn clear_for_task_removes_in_flight() {
        let mut b = IpcBroker::new();
        let m1 = Message::try_build_direct(id(1), id(2), b"a").unwrap();
        assert!(b.try_send(id(1), &m1).is_ok());
        let m2 = Message::try_build_direct(id(2), id(1), b"b").unwrap();
        assert!(b.try_send(id(2), &m2).is_ok());
        b.clear_for_task(id(1));
        assert!(b.slot_is_empty(id(1), id(2)));
        assert!(b.slot_is_empty(id(2), id(1)));
    }

    #[test]
    fn payload_too_large_rejected() {
        let mut b = IpcBroker::new();
        let mut m = Message::new_zeroed();
        m.sender = id(1);
        m.receiver = id(2);
        m.payload_len = 257;
        assert_eq!(b.try_send(id(1), &m), Err(IpcError::PayloadTooLarge));
    }

    #[test]
    fn wrong_sender_rejected() {
        let mut b = IpcBroker::new();
        let mut m = Message::new_zeroed();
        m.sender = id(2);
        m.receiver = id(1);
        m.payload_len = 0;
        assert_eq!(b.try_send(id(1), &m), Err(IpcError::WrongSender));
    }

    #[test]
    fn unsupported_op_rejected() {
        let mut b = IpcBroker::new();
        let mut m = Message::new_zeroed();
        m.sender = id(1);
        m.receiver = id(2);
        m.op = 0;
        m.payload_len = 0;
        assert_eq!(b.try_send(id(1), &m), Err(IpcError::UnsupportedOp));
        assert!(b.slot_is_empty(id(1), id(2)));
    }
}
