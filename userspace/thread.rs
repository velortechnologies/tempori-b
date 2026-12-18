//! Native threads for the QEMU dynamic profile. No global allocator required.
use super::Selector;
pub use super::dynamic::Policy;
use super::{caps::invoke, heap, process};
use core::{
    cell::UnsafeCell,
    marker::PhantomData,
    sync::atomic::{AtomicU64, Ordering::*},
};
pub type Tid = u64;
pub type Result<T> = core::result::Result<T, u64>;
pub fn current() -> Result<Tid> {
    invoke(Selector::THREAD_ID, 0, 0, 0)
}
pub fn cancelled() -> bool {
    invoke(Selector::THREAD_CANCELLED, 0, 0, 0) == Ok(1)
}
pub fn signal(t: Tid, bits: u64) -> Result<()> {
    process::signal(t, bits)
}
pub fn wait_signal(mask: u64, deadline: u64) -> Result<u64> {
    process::wait_signal(mask, deadline)
}
pub fn exit(code: u32) -> ! {
    super::exit(code as u64)
}
pub trait Termination {
    fn status(self) -> u32;
}
impl Termination for () {
    fn status(self) -> u32 {
        0
    }
}
impl Termination for u32 {
    fn status(self) -> u32 {
        self
    }
}
struct Start<F> {
    published: AtomicU64,
    f: F,
}
unsafe extern "C" fn trampoline<F: FnOnce() -> R + Send + 'static, R: Termination>(
    arg: *const usize,
) -> ! {
    let p = unsafe { arg.read() as *mut Start<F> };
    unsafe {
        while (*p).published.load(Acquire) == 0 {
            core::hint::spin_loop()
        }
        let f = core::ptr::addr_of!((*p).f).read();
        heap::release(p.cast());
        exit(f().status())
    }
}
#[derive(Clone, Copy)]
pub struct Builder {
    cpu: u8,
    priority: u8,
    policy: Policy,
    bytes: usize,
    held: bool,
}
impl Default for Builder {
    fn default() -> Self {
        Self::new()
    }
}
impl Builder {
    pub const fn new() -> Self {
        Self {
            cpu: 1,
            priority: 1,
            policy: Policy::RoundRobin,
            bytes: 16384,
            held: false,
        }
    }
    pub fn cpu(mut self, v: u8) -> Self {
        self.cpu = v;
        self
    }
    pub fn priority(mut self, v: u8) -> Self {
        self.priority = v;
        self
    }
    pub fn policy(mut self, v: Policy) -> Self {
        self.policy = v;
        self
    }
    pub fn stack_size(mut self, v: usize) -> Self {
        self.bytes = v;
        self
    }
    pub fn suspended(mut self) -> Self {
        self.held = true;
        self
    }
    pub fn spawn<F: FnOnce() -> R + Send + 'static, R: Termination>(
        self,
        f: F,
    ) -> Result<JoinHandle> {
        current()?;
        let kind = match self.policy {
            Policy::Fifo => 0,
            Policy::RoundRobin => 1,
            Policy::Edf(ns) => 2 | ((ns as u64) << 16),
        };
        let cfg =
            self.cpu as u64 | (self.priority as u64) << 8 | kind << 16 | (self.held as u64) << 24;
        let p = heap::allocate(size_of::<Start<F>>(), align_of::<Start<F>>()) as *mut Start<F>;
        if p.is_null() {
            return Err(12);
        }
        unsafe {
            p.write(Start {
                published: AtomicU64::new(0),
                f,
            });
            (*p).published.store(1, Release);
            let mut a = trampoline::<F, R> as *const () as u64;
            let mut b = p as u64;
            core::arch::asm!("svc #26",in("x8")Selector::THREAD_SPAWN as u64,inlateout("x0")a,inlateout("x1")b,in("x2")cfg,in("x3")self.bytes.div_ceil(4096) as u64);
            if b != 0 {
                core::ptr::drop_in_place(p);
                heap::release(p.cast());
                return Err(b);
            }
            Ok(JoinHandle(a, PhantomData))
        }
    }
}
/// Leader-owned. Explicitly join or detach; dropping alone retains status until process exit.
#[must_use]
pub struct JoinHandle(Tid, PhantomData<*mut ()>);
impl JoinHandle {
    pub fn id(&self) -> Tid {
        self.0
    }
    pub fn resume(&self) -> Result<()> {
        invoke(Selector::THREAD_RESUME, self.0, 0, 0).map(|_| ())
    }
    pub fn cancel(&self) -> Result<()> {
        invoke(Selector::THREAD_CANCEL, self.0, 0, 0).map(|_| ())
    }
    pub fn join_until(&self, deadline: u64) -> Result<u64> {
        invoke(Selector::THREAD_JOIN, self.0, deadline, 0)
    }
    pub fn join(self) -> Result<u64> {
        self.join_until(u64::MAX)
    }
    pub fn detach(self) -> Result<()> {
        invoke(Selector::THREAD_DETACH, self.0, 0, 0).map(|_| ())
    }
}
pub fn futex_wait(word: &AtomicU64, value: u64, deadline: u64) -> Result<()> {
    invoke(Selector::FUTEX_WAIT, word.as_ptr() as u64, value, deadline).map(|_| ())
}
pub fn futex_wake(word: &AtomicU64, count: u64) -> Result<u64> {
    invoke(Selector::FUTEX_WAKE, word.as_ptr() as u64, count, 0)
}
/// Nonrecursive PI mutex. Owner death fails closed (4); never steal a guard.
pub struct Mutex<T> {
    owner: AtomicU64,
    data: UnsafeCell<T>,
}
unsafe impl<T: Send> Sync for Mutex<T> {}
pub struct Guard<'a, T>(&'a Mutex<T>, PhantomData<*mut ()>);
impl<T> Mutex<T> {
    pub const fn new(data: T) -> Self {
        Self {
            owner: AtomicU64::new(0),
            data: UnsafeCell::new(data),
        }
    }
    pub fn lock(&self) -> Result<Guard<'_, T>> {
        self.lock_until(u64::MAX)
    }
    pub fn lock_until(&self, end: u64) -> Result<Guard<'_, T>> {
        let tid = current()? + 1;
        loop {
            match self.owner.compare_exchange(0, tid, Acquire, Relaxed) {
                Ok(_) => return Ok(Guard(self, PhantomData)),
                Err(id) if id == tid => return Err(9),
                Err(id) => match invoke(
                    Selector::FUTEX_LOCK_WAIT,
                    self.owner.as_ptr() as u64,
                    id,
                    end,
                ) {
                    Ok(_) | Err(2) => (),
                    Err(e) => return Err(e),
                },
            }
        }
    }
}
impl<T> core::ops::Deref for Guard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.0.data.get() }
    }
}
impl<T> core::ops::DerefMut for Guard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.0.data.get() }
    }
}
impl<T> Drop for Guard<'_, T> {
    fn drop(&mut self) {
        self.0.owner.store(0, Release);
        let _ = futex_wake(&self.0.owner, u64::MAX);
    }
}
/// Current pinned logical processor.
pub fn cpu() -> Result<u8> {
    invoke(Selector::CPU_ID, 0, 0, 0).map(|v| v as u8)
}
/// Supervisor only, before resuming the suspended child process.
pub fn grant_cpu(pid: process::Pid, cpu: u8) -> Result<()> {
    invoke(Selector::PROC_GRANT_CPU, pid, cpu as u64, 0).map(|_| ())
}
