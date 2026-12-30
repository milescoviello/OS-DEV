use core::arch::asm;
use core::cell::UnsafeCell;
use core::hint::spin_loop;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, AtomicU8, Ordering::*};

use crate::memory::flush;
use crate::wait::Waiters;
use crate::{cpu, task};

const SPINS_BEFORE_SLEEP: u32 = 1000;

/// Interrupts stay off while the lock is held: a task that is preempted with it would leave its CPU spinning.
pub struct Lock<T> {
    held: AtomicBool,
    value: UnsafeCell<T>,
}

// SAFETY: the guard is the only way to the value, and only one exists at a time.
unsafe impl<T: Send> Sync for Lock<T> {}

pub struct Guard<'a, T> {
    lock: &'a Lock<T>,
    _interrupts: NoInterrupts,
}

/// Interrupts stay off until this is dropped. They come back on only if they were on before.
pub struct NoInterrupts {
    were_on: bool,
}

#[cfg(test)]
impl NoInterrupts {
    pub fn new() -> Self {
        Self { were_on: false }
    }
}

fn are_interrupts_on() -> bool {
    const INTERRUPTS_ON: u64 = 1 << 9;
    let flags: u64;
    // SAFETY: only reads the flags.
    unsafe { asm!("pushfq", "pop {}", out(reg) flags) };
    flags & INTERRUPTS_ON != 0
}

#[cfg(not(test))]
impl NoInterrupts {
    pub fn new() -> Self {
        let were_on = are_interrupts_on();
        // SAFETY: `drop` turns them on again.
        unsafe { asm!("cli", options(nomem, nostack)) };
        Self { were_on }
    }
}

impl Drop for NoInterrupts {
    fn drop(&mut self) {
        if self.were_on {
            // SAFETY: they were on when this value turned them off.
            unsafe { asm!("sti", options(nomem, nostack)) };
        }
    }
}

/// The caller holds no `Lock`. System calls get here with interrupts off, and waiting that way would stop this CPU.
pub fn with_interrupts<T>(run: impl FnOnce() -> T) -> T {
    let were_off = !are_interrupts_on();
    if were_off {
        cpu::enable_interrupts();
    }
    let result = run();
    if were_off {
        core::mem::forget(NoInterrupts::new());
    }
    result
}

impl<T> Lock<T> {
    pub const fn new(value: T) -> Self {
        Self { held: AtomicBool::new(false), value: UnsafeCell::new(value) }
    }

    pub fn lock(&self) -> Guard<'_, T> {
        let interrupts = NoInterrupts::new();
        while self.held.swap(true, Acquire) {
            flush::spin();
        }
        Guard { lock: self, _interrupts: interrupts }
    }
}

impl<T> Deref for Guard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        // SAFETY: this guard holds the lock.
        unsafe { &*self.lock.value.get() }
    }
}

impl<T> DerefMut for Guard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: this guard holds the lock.
        unsafe { &mut *self.lock.value.get() }
    }
}

impl<T> Drop for Guard<'_, T> {
    fn drop(&mut self) {
        self.lock.held.store(false, Release);
    }
}

const FREE: u8 = 0;
const HELD: u8 = 1;
const WANTED: u8 = 2;
const PASSED_ON: u8 = 3;

/// For tasks only: the holder can sleep and interrupts stay on, so an interrupt handler could wait here forever. A task
/// that waits sleeps, so it must not hold a `Lock`.
pub struct TaskLock<T> {
    state: AtomicU8,
    waiters: Lock<Waiters>,
    value: UnsafeCell<T>,
}

// SAFETY: the guard is the only way to the value, and only one exists at a time.
unsafe impl<T: Send> Sync for TaskLock<T> {}

pub struct TaskGuard<'a, T>(&'a TaskLock<T>);

impl<T> TaskLock<T> {
    pub const fn new(value: T) -> Self {
        Self { state: AtomicU8::new(FREE), waiters: Lock::new(Waiters::new()), value: UnsafeCell::new(value) }
    }

    pub fn lock(&self) -> TaskGuard<'_, T> {
        // Counted before it is taken, or a task that is stopped in between would keep it.
        task::count_lock(1);
        if !(0..SPINS_BEFORE_SLEEP).any(|_| self.is_taken_now()) {
            self.wait();
        }
        TaskGuard(self)
    }

    fn is_taken_now(&self) -> bool {
        let is_taken = self.state.compare_exchange(FREE, HELD, Acquire, Relaxed).is_ok();
        if !is_taken {
            spin_loop();
        }
        is_taken
    }

    fn take_or_join(&self, has_waited: bool) -> bool {
        let mut waiters = self.waiters.lock();
        let before = self.state.swap(WANTED, Acquire);
        let is_taken = before == FREE || before == PASSED_ON && has_waited;
        if is_taken {
            waiters.leave()
        } else {
            waiters.join();
            if before == PASSED_ON {
                self.state.store(PASSED_ON, Release);
            }
        }
        is_taken
    }

    fn wait(&self) {
        let mut has_waited = false;
        while !self.take_or_join(core::mem::replace(&mut has_waited, true)) {
            if task::can_block() {
                task::block();
            } else {
                // The holder may be asking every CPU to forget a page, and system calls have interrupts off.
                flush::pay();
                with_interrupts(task::give_way);
            }
        }
        // The wake-up can have been one for what the caller waits for itself.
        task::look_again();
    }
}

impl<T> TaskGuard<'_, T> {
    /// The usual end lets this task take the lock again before one that waits has woken up. One that needs it again and
    /// again keeps the others out that way.
    pub fn hand_over(self) {
        let mut waiters = self.0.waiters.lock();
        if waiters.is_empty() {
            return drop(waiters);
        }
        self.0.state.store(PASSED_ON, Release);
        waiters.wake_first();
        drop(waiters);
        core::mem::forget(self);
        task::count_lock(-1);
    }
}

impl<T> Deref for TaskGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        // SAFETY: this guard holds the lock.
        unsafe { &*self.0.value.get() }
    }
}

impl<T> DerefMut for TaskGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: this guard holds the lock.
        unsafe { &mut *self.0.value.get() }
    }
}

impl<T> Drop for TaskGuard<'_, T> {
    fn drop(&mut self) {
        // The one that wakes marks the lock as wanted again, so the others hear of it when it is done.
        if self.0.state.swap(FREE, Release) == WANTED {
            self.0.waiters.lock().wake_first();
        }
        task::count_lock(-1);
    }
}
