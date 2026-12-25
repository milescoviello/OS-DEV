use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int};

use capi::export;
use capi::memory::text;

use super::{Process, pointer};
use crate::bindings::app;
use crate::lock::Lock;

const MOST_PAGES: usize = 3;
const LONGEST_ADDRESS: usize = 159;

struct New {
    process: Process,
    id: c_int,
}

struct Waiting {
    new: VecDeque<New>,
    pages: VecDeque<Vec<u8>>,
}

/// For the window manager, which looks here once per picture.
static WAITING: Lock<Waiting> = Lock::new(Waiting { new: VecDeque::new(), pages: VecDeque::new() });

impl New {
    fn is_there(&self) -> bool {
        self.process.is_used() && self.process.id() == self.id
    }
}

impl Waiting {
    /// Before the window manager runs, more programs can start and end than have a place in the process table.
    fn add(&mut self, process: Process) {
        self.new.retain(New::is_there);
        self.new.push_back(New { process, id: process.id() });
    }

    fn take(&mut self) -> Option<Process> {
        core::iter::from_fn(|| self.new.pop_front()).find(New::is_there).map(|new| new.process)
    }
}

pub fn add(process: Process) {
    WAITING.lock().add(process);
}

export! {
    fn app_take_pending() -> *mut app { pointer(WAITING.lock().take()) }
}

export! {
    unsafe fn app_browse(address: *const c_char) {
        let address = text(address);
        let mut waiting = WAITING.lock();
        if waiting.pages.len() < MOST_PAGES {
            waiting.pages.push_back(address[..address.len().min(LONGEST_ADDRESS)].to_vec());
        }
    }
    unsafe fn app_take_browse(out: *mut c_char, room: c_int) -> c_int {
        let Some(address) = WAITING.lock().pages.pop_front() else { return 0 };
        super::names::copy_out(&address, out, usize::try_from(room).unwrap_or(0));
        1
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::processes::tests;

    #[test]
    fn programs_that_ended_do_not_keep_others_from_a_window() {
        let _turn = tests::take_turn();
        let mut waiting = Waiting { new: VecDeque::new(), pages: VecDeque::new() };
        for id in 0..100 {
            let ended = tests::start(id);
            waiting.add(ended);
            tests::end(ended);
        }
        let (first, second) = (tests::start(100), tests::start(101));
        waiting.add(first);
        waiting.add(second);
        assert_eq!(waiting.new.len(), 2);
        assert!(waiting.take() == Some(first));
        tests::end(second);
        let other = tests::start(102);
        assert!(other == second && waiting.take().is_none());
        [first, other].into_iter().for_each(tests::end);
    }
}
