//! Kernel-brokered message IPC (stage 0): one in-flight message per `(sender, receiver)` pair.
//! Owned inline payload only — see `rtos/meetings/ipc-v1` (Tabularium). The Emperor’s broker
//! admits no unsanctioned borrows across the veil.

#[cfg(all(target_arch = "aarch64", not(test)))]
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

/// Reserved kernel IPC endpoint (`1_000_000..=10_000_000`) — **not** a [`TaskId`] slot index.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ServiceId(u32);

impl ServiceId {
    pub const KERNEL_SERVICE_MIN: u32 = 1_000_000;
    pub const KERNEL_SERVICE_MAX: u32 = 10_000_000;
    pub const UART_LOG: Self = Self(Self::KERNEL_SERVICE_MIN);

    pub const fn new(raw: u32) -> Option<Self> {
        if raw >= Self::KERNEL_SERVICE_MIN && raw <= Self::KERNEL_SERVICE_MAX {
            Some(Self(raw))
        } else {
            None
        }
    }

    #[must_use]
    pub const fn raw(self) -> u32 {
        self.0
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
    /// Task destination (`0..IPC_MAX_TASKS`) **or** [`ServiceId::raw()`] for kernel services.
    pub recv_raw: u32,
    pub payload_len: u16,
    pub payload: [u8; 256],
}

const _: () = assert!(size_of::<Message>() == 280);

impl Message {
    #[must_use]
    pub const fn new_zeroed() -> Self {
        Self {
            flags: MSG_FLAG_NONE,
            op: MSG_OP_DIRECT,
            _pad: 0,
            sender: TaskId(0),
            recv_raw: 0,
            payload_len: 0,
            payload: [0; 256],
        }
    }

    #[must_use]
    pub fn recv_task(self) -> Option<TaskId> {
        if self.recv_raw < IPC_MAX_TASKS as u32 {
            TaskId::new(self.recv_raw as u16)
        } else {
            None
        }
    }

    #[must_use]
    pub fn recv_service(self) -> Option<ServiceId> {
        ServiceId::new(self.recv_raw)
    }

    /// Build a direct message with `flags == 0`, `op == MSG_OP_DIRECT`, and payload copied from `data`.
    pub fn try_build_direct(
        sender: TaskId,
        receiver: TaskId,
        data: &[u8],
    ) -> Result<Self, IpcError> {
        Self::with_payload(sender, u32::from(receiver.raw()), data)
    }

    /// Fire-and-forget log line to [`ServiceId::UART_LOG`] (bounded ring; drop-newest on overflow).
    pub fn try_build_uart_log(sender: TaskId, data: &[u8]) -> Result<Self, IpcError> {
        Self::with_payload(sender, ServiceId::UART_LOG.raw(), data)
    }

    fn with_payload(sender: TaskId, recv_raw: u32, data: &[u8]) -> Result<Self, IpcError> {
        let mut m = Self::new_zeroed();
        let dst = m
            .payload
            .get_mut(..data.len())
            .ok_or(IpcError::PayloadTooLarge)?;
        dst.copy_from_slice(data);
        m.payload_len = data.len() as u16;
        m.sender = sender;
        m.recv_raw = recv_raw;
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

    /// Validation order: `flags`, `op`, `sender == current`, `payload_len`, destination, slot availability.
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
        let payload = req
            .payload
            .get(..usize::from(req.payload_len))
            .ok_or(IpcError::PayloadTooLarge)?;

        let raw = req.recv_raw;
        if let Some(svc) = ServiceId::new(raw) {
            if svc == ServiceId::UART_LOG {
                let _queued = crate::async_log::try_push(req.sender.raw(), payload);
                return Ok(());
            }
            return Err(IpcError::NoSuchTask);
        }

        let recv = if raw < IPC_MAX_TASKS as u32 {
            TaskId::new(raw as u16).ok_or(IpcError::NoSuchTask)?
        } else {
            return Err(IpcError::NoSuchTask);
        };
        let s = usize::from(current.raw());
        let r = usize::from(recv.raw());
        if s >= IPC_MAX_TASKS || r >= IPC_MAX_TASKS {
            return Err(IpcError::NoSuchTask);
        }
        if !matches!(self.slots[s][r], Slot::Empty) {
            return Err(IpcError::SlotBusy);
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

#[cfg(all(target_arch = "aarch64", not(test)))]
#[inline]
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

#[cfg(any(not(target_arch = "aarch64"), test))]
#[inline]
#[cfg_attr(test, allow(dead_code))]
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
    use core::mem::MaybeUninit;

    use super::*;

    fn id(n: u16) -> TaskId {
        TaskId::new(n).unwrap()
    }

    #[test]
    fn send_no_such_task_slot_unchanged() {
        let mut b = IpcBroker::new();
        let mut m = Message::new_zeroed();
        m.sender = id(1);
        m.recv_raw = 99;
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
        m.recv_raw = u32::from(id(2).raw());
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
    fn inline_capacity_matches_for_both_routes() {
        let bytes = [0xa5; 257];
        for m in [
            Message::try_build_direct(id(1), id(2), &bytes[..256]),
            Message::try_build_uart_log(id(1), &bytes[..256]),
        ] {
            let m = m.unwrap();
            assert_eq!(m.payload_len, 256);
            assert_eq!(m.payload, bytes[..256]);
        }
        assert!(matches!(
            Message::try_build_direct(id(1), id(2), &bytes),
            Err(IpcError::PayloadTooLarge)
        ));
        assert!(matches!(
            Message::try_build_uart_log(id(1), &bytes),
            Err(IpcError::PayloadTooLarge)
        ));
    }

    #[test]
    fn payload_too_large_rejected() {
        let mut b = IpcBroker::new();
        let mut m = Message::new_zeroed();
        m.sender = id(1);
        m.recv_raw = u32::from(id(2).raw());
        m.payload_len = 257;
        assert_eq!(b.try_send(id(1), &m), Err(IpcError::PayloadTooLarge));
    }

    #[test]
    fn wrong_sender_rejected() {
        let mut b = IpcBroker::new();
        let mut m = Message::new_zeroed();
        m.sender = id(2);
        m.recv_raw = u32::from(id(1).raw());
        m.payload_len = 0;
        assert_eq!(b.try_send(id(1), &m), Err(IpcError::WrongSender));
    }

    #[test]
    fn unsupported_op_rejected() {
        let mut b = IpcBroker::new();
        let mut m = Message::new_zeroed();
        m.sender = id(1);
        m.recv_raw = u32::from(id(2).raw());
        m.op = 0;
        m.payload_len = 0;
        assert_eq!(b.try_send(id(1), &m), Err(IpcError::UnsupportedOp));
        assert!(b.slot_is_empty(id(1), id(2)));
    }

    #[test]
    fn uart_log_service_routes_to_async_ring() {
        let _g = crate::async_log::lock_ring_for_tests();
        crate::async_log::reset_queue_for_tests();
        let mut b = IpcBroker::new();
        let m = Message::try_build_uart_log(id(1), b"throne-bytes").unwrap();
        assert_eq!(m.recv_raw, ServiceId::UART_LOG.raw());
        assert!(b.try_send(id(1), &m).is_ok());
        let mut slot = MaybeUninit::uninit();
        assert!(crate::async_log::pop_into(&mut slot));
        let got = unsafe { slot.assume_init() };
        assert_eq!(got.task_raw(), 1);
        assert_eq!(got.payload(), b"throne-bytes");
    }
}
