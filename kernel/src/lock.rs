use core::arch::asm;
use core::cell::UnsafeCell;
use core::hint::spin_loop;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, Ordering::*};

/// Interrupts stay off while the lock is held: a task that is preempted with it would leave its CPU spinning.
pub struct Lock<T> {
    held: AtomicBool,
    value: UnsafeCell<T>,
}

// SAFETY: the guard is the only way to the value, and only one exists at a time.
unsafe impl<T: Send> Sync for Lock<T> {}

pub struct Guard<'a, T> {
    lock: &'a Lock<T>,
    enable_interrupts: bool,
}

#[cfg(test)]
fn turn_interrupts_off() -> bool {
    false
}

#[cfg(not(test))]
fn turn_interrupts_off() -> bool {
    const INTERRUPTS_ENABLED: u64 = 1 << 9;
    let flags: u64;
    // SAFETY: reads the flags and turns interrupts off, which the guard undoes.
    unsafe { asm!("pushfq", "pop {}", "cli", out(reg) flags) };
    flags & INTERRUPTS_ENABLED != 0
}

impl<T> Lock<T> {
    pub const fn new(value: T) -> Self {
        Self { held: AtomicBool::new(false), value: UnsafeCell::new(value) }
    }

    pub fn lock(&self) -> Guard<'_, T> {
        let enable_interrupts = turn_interrupts_off();
        while self.held.swap(true, Acquire) {
            spin_loop();
        }
        Guard { lock: self, enable_interrupts }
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
        if self.enable_interrupts {
            // SAFETY: they were on when this guard turned them off.
            unsafe { asm!("sti", options(nomem, nostack)) };
        }
    }
}

/// For tasks only: the holder can sleep and interrupts stay on, so an interrupt handler could wait here forever.
pub struct TaskLock<T> {
    held: AtomicBool,
    value: UnsafeCell<T>,
}

// SAFETY: the guard is the only way to the value, and only one exists at a time.
unsafe impl<T: Send> Sync for TaskLock<T> {}

pub struct TaskGuard<'a, T>(&'a TaskLock<T>);

impl<T> TaskLock<T> {
    pub const fn new(value: T) -> Self {
        Self { held: AtomicBool::new(false), value: UnsafeCell::new(value) }
    }

    pub fn lock(&self) -> TaskGuard<'_, T> {
        while self.held.swap(true, Acquire) {
            spin_loop();
        }
        TaskGuard(self)
    }
}

impl<T> Deref for TaskGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        // SAFETY: this guard holds the lock.
        unsafe { &*self.0.value.get() }
    }
}

impl<T> Drop for TaskGuard<'_, T> {
    fn drop(&mut self) {
        self.0.held.store(false, Release);
    }
}
