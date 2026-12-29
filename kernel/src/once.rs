use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU8, Ordering::*};

use crate::memory::flush;

const EMPTY: u8 = 0;
const FILLING: u8 = 1;
const READY: u8 = 2;

pub struct Once<T> {
    state: AtomicU8,
    value: UnsafeCell<Option<T>>,
}

// SAFETY: one caller writes the value before `READY` is set, and it is only read after that.
unsafe impl<T: Send + Sync> Sync for Once<T> {}

impl<T> Once<T> {
    pub const fn new() -> Self {
        Self { state: AtomicU8::new(EMPTY), value: UnsafeCell::new(None) }
    }

    pub fn done(&self) -> Option<&T> {
        // SAFETY: the value is written before `READY` is set and stays as it is.
        if self.state.load(Acquire) == READY { unsafe { &*self.value.get() }.as_ref() } else { None }
    }

    /// `make` must not call this again: the second call would wait for the first forever.
    pub fn get(&self, make: impl FnOnce() -> T) -> &T {
        if self.state.compare_exchange(EMPTY, FILLING, Acquire, Acquire).is_ok() {
            let value = make();
            // SAFETY: only the caller that moved the state from `EMPTY` gets here, and nobody reads before `READY`.
            unsafe { *self.value.get() = Some(value) };
            self.state.store(READY, Release);
        }
        while self.state.load(Acquire) != READY {
            flush::spin();
        }
        // SAFETY: the value is written and stays as it is.
        match unsafe { &*self.value.get() } {
            Some(value) => value,
            None => unreachable!(),
        }
    }
}
