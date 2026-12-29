use alloc::vec::Vec;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicI32, Ordering::*};

use crate::lock::Lock;
use crate::processes::Process;
use crate::signals;
use crate::task::{self, Task};

const USUAL: usize = 8;

/// A task that waits here is taken off when it is woken, when it stops waiting and when it ends, so no wake-up ever
/// reaches it later, while it waits for something else. They are in the order in which they came.
pub struct Waiters {
    usual: [*mut Task; USUAL],
    more: Vec<*mut Task>,
    times_woken: u32,
}

// SAFETY: the tasks are only used to wake them, which any CPU may do.
unsafe impl Send for Waiters {}

/// How many lists a task is in, because most tasks end in none of the thousands there are. A list counts a task down as
/// the last thing it does with it: whoever frees the task waits for the locks of the lists until then.
fn count_list(task: *mut Task, change: i32) {
    if !task.is_null() {
        // SAFETY: a task leaves every list before it is freed. Other CPUs change the number at the same time.
        unsafe { AtomicI32::from_ptr(&raw mut (*task).lists) }.fetch_add(change, AcqRel);
    }
}

/// # Safety
/// `task` is allocated.
pub unsafe fn is_in_a_list(task: *mut Task) -> bool {
    // SAFETY: passed on to the caller.
    unsafe { AtomicI32::from_ptr(&raw mut (*task).lists) }.load(Acquire) != 0
}

impl Waiters {
    pub const fn new() -> Self {
        Self { usual: [null_mut(); USUAL], more: Vec::new(), times_woken: 0 }
    }

    fn position(&self, task: *mut Task) -> Option<usize> {
        self.usual.iter().chain(&self.more).position(|&waiting| waiting == task)
    }

    /// Without memory the task looks again a little later, instead of waiting for a wake-up that skips it.
    pub fn join(&mut self) {
        let task = task::current();
        if self.position(task).is_some() {
            return;
        }
        if let Some(place) = self.usual.iter_mut().find(|place| place.is_null()) {
            *place = task;
        } else if self.more.try_reserve(1).is_ok() {
            self.more.push(task);
        } else {
            return task::wait_only_shortly();
        }
        count_list(task, 1);
    }

    pub fn join_if(&mut self, wait: Wait) {
        if wait == Wait::Join {
            self.join();
        }
    }

    pub fn leave(&mut self) {
        self.forget(task::current());
    }

    pub fn hear(&mut self, joins: bool) {
        if joins {
            self.join();
        } else {
            self.leave();
        }
    }

    pub fn is_empty(&self) -> bool {
        self.usual[0].is_null()
    }

    pub fn times_woken(&self) -> u32 {
        self.times_woken
    }

    pub fn forget(&mut self, task: *mut Task) {
        if let Some(index) = self.position(task).filter(|_| !task.is_null()) {
            self.remove(index);
            count_list(task, -1);
        }
    }

    fn remove(&mut self, index: usize) {
        if let Some(in_more) = index.checked_sub(USUAL) {
            self.more.remove(in_more);
            return;
        }
        self.usual.copy_within(index + 1.., index);
        self.usual[USUAL - 1] = if self.more.is_empty() { null_mut() } else { self.more.remove(0) };
    }

    pub fn wake(&mut self) {
        let times_woken = self.times_woken.wrapping_add(1);
        let Self { usual, more, .. } = core::mem::replace(self, Self { times_woken, ..Self::new() });
        for task in usual.into_iter().chain(more).take_while(|task| !task.is_null()) {
            // SAFETY: a task leaves every list before it is freed.
            unsafe { task::wake(task) };
            count_list(task, -1);
        }
    }

    pub fn wake_first(&mut self) {
        let first = self.usual[0];
        if !first.is_null() {
            self.remove(0);
            // SAFETY: as in `wake`.
            unsafe { task::wake(first) };
            count_list(first, -1);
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
