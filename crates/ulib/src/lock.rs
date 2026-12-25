use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU32, Ordering::*};

use crate::bindings::SYS_futex;
use crate::calls::call;

const FREE: u32 = 0;
const TAKEN: u32 = 1;
const TAKEN_AND_WANTED: u32 = 2;

pub struct Lock<T> {
    state: AtomicU32,
    value: UnsafeCell<T>,
}

// SAFETY: `with` lets one thread at a time at the value.
unsafe impl<T: Send> Sync for Lock<T> {}

impl<T> Lock<T> {
    pub const fn new(value: T) -> Self {
        Self { state: AtomicU32::new(FREE), value: UnsafeCell::new(value) }
    }

    fn futex(&self, operation: u64, value: u32) {
        const FOREVER: u64 = u64::MAX;
        // SAFETY: the kernel only reads the state.
        unsafe { call(SYS_futex, [self.state.as_ptr().addr() as u64, operation, value.into(), FOREVER, 0, 0]) };
    }

    pub fn with<R>(&self, action: impl FnOnce(&mut T) -> R) -> R {
        const WAIT: u64 = 0;
        const WAKE: u64 = 1;
        if self.state.compare_exchange(FREE, TAKEN, Acquire, Relaxed).is_err() {
            while self.state.swap(TAKEN_AND_WANTED, Acquire) != FREE {
                self.futex(WAIT, TAKEN_AND_WANTED);
            }
        }
        // SAFETY: the state says that nobody else is here.
        let result = action(unsafe { &mut *self.value.get() });
        if self.state.swap(FREE, Release) == TAKEN_AND_WANTED {
            self.futex(WAKE, 1);
        }
        result
    }
}
