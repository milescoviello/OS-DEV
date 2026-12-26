use core::ptr::null_mut;

use crate::lock::Lock;
use crate::processes::Process;
use crate::signals;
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

pub fn is_interrupted() -> bool {
    signals::is_any_deliverable() || Process::current().is_none_or(Process::is_ending)
}

/// A signal or the end of the process gets a task out without a result. Other wake-ups do not, because one that was
/// meant for an earlier wait can arrive during the next.
#[inline(always)]
pub fn wait_until_signal<T, R>(state: &Lock<T>, attempt: impl FnMut(&mut T, Wait) -> Option<R>) -> Option<R> {
    wait_until(state, attempt, task::block, is_interrupted)
}

#[inline(always)]
fn wait_until<T, R>(
    state: &Lock<T>,
    mut attempt: impl FnMut(&mut T, Wait) -> Option<R>,
    block: impl Fn(),
    is_over: impl Fn() -> bool,
) -> Option<R> {
    loop {
        let found = attempt(&mut state.lock(), Wait::Join);
        if found.is_some() {
            return found;
        }
        block();
        if is_over() {
            return attempt(&mut state.lock(), Wait::GiveUp);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    Join,
    GiveUp,
}

#[cfg(test)]
mod tests {
    use core::cell::Cell;

    use super::*;

    #[test]
    fn a_wake_up_without_a_result_does_not_end_a_wait() {
        let state = Lock::new(0);
        let wakes = Cell::new(0);
        let take = |value: &mut i32, _| (*value > 0).then(|| core::mem::take(value));
        let wake = || {
            wakes.set(wakes.get() + 1);
            if wakes.get() == 3 {
                *state.lock() = 7;
            }
        };
        assert_eq!(wait_until(&state, take, wake, || false), Some(7));
        assert_eq!(wait_until(&state, take, wake, || true), None);
    }
}
