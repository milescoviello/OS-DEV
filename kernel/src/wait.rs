use core::ptr::null_mut;

use crate::lock::Lock;
use crate::task::{self, Task};

const MOST: usize = 8;

/// A task that waits here is taken off when it is woken, when it stops waiting and when it ends, so no wake-up ever
/// reaches it later, while it waits for something else.
#[derive(Clone, Copy)]
pub struct Waiters([*mut Task; MOST]);

// SAFETY: the tasks are only used to wake them, which any CPU may do.
unsafe impl Send for Waiters {}

impl Waiters {
    pub const fn new() -> Self {
        Self([null_mut(); MOST])
    }

    /// Without room the task is woken again at once and tries anew, instead of waiting for a wake-up that skips it.
    pub fn join(&mut self) {
        let task = task::current();
        if self.0.contains(&task) {
            return;
        }
        match self.0.iter_mut().find(|slot| slot.is_null()) {
            Some(slot) => *slot = task,
            None => task::do_not_wait(),
        }
    }

    pub fn join_if(&mut self, wait: Wait) {
        if wait == Wait::Join {
            self.join();
        }
    }

    pub fn is_full(&self) -> bool {
        !self.0.contains(&null_mut())
    }

    pub fn has_any(&self) -> bool {
        self.0.iter().any(|task| !task.is_null())
    }

    pub fn leave(&mut self) {
        self.forget(task::current());
    }

    pub fn forget(&mut self, task: *mut Task) {
        self.0.iter_mut().filter(|slot| **slot == task).for_each(|slot| *slot = null_mut());
    }

    pub fn wake(&mut self) {
        for task in core::mem::replace(self, Self::new()).0 {
            if !task.is_null() {
                // SAFETY: a task leaves every list before it is freed.
                unsafe { task::wake(task) };
            }
        }
    }
}

/// `attempt` joins the waiters when it returns nothing.
#[inline(always)]
pub fn wait<T, R>(state: &Lock<T>, mut attempt: impl FnMut(&mut T) -> Option<R>) -> R {
    loop {
        if let Some(result) = attempt(&mut state.lock()) {
            return result;
        }
        task::block();
    }
}

/// Ends after one wake-up, whatever caused it: a signal has to get a task out of these waits.
#[inline(always)]
pub fn wait_once<T, R>(state: &Lock<T>, mut attempt: impl FnMut(&mut T, Wait) -> Option<R>) -> Option<R> {
    let first = attempt(&mut state.lock(), Wait::Join);
    if first.is_some() {
        return first;
    }
    task::block();
    attempt(&mut state.lock(), Wait::GiveUp)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    Join,
    GiveUp,
}
