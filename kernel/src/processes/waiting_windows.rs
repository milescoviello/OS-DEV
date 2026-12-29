use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::ffi::c_int;

use super::Process;
use crate::descriptors;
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

/// A program that was started from a remote login writes to that, and its window would stay empty. One that was started
/// from another program with a window writes there.
fn needs_window(process: &Process) -> bool {
    let is_shown_elsewhere = process.shown_in().is_some_and(|other| other != *process);
    !process.is_linux() || descriptors::has_console(*process) && !is_shown_elsewhere
}

pub fn add(process: Process) {
    if needs_window(&process) {
        WAITING.lock().add(process);
    }
}

pub fn open_page(address: &[u8]) {
    let mut waiting = WAITING.lock();
    if waiting.pages.len() < MOST_PAGES {
        waiting.pages.push_back(address[..address.len().min(LONGEST_ADDRESS)].to_vec());
    }
}

/// A shell sends the output of a new program elsewhere only after it has made the program.
pub fn next() -> Option<Process> {
    core::iter::from_fn(|| WAITING.lock().take()).find(needs_window)
}

pub fn next_page() -> Option<Vec<u8>> {
    WAITING.lock().pages.pop_front()
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::processes::tests;

    #[test]
    fn a_program_that_gave_its_output_away_gets_no_window() {
        let _turn = tests::take_turn();
        let (linux, own) = (tests::start(200), tests::start(201));
        linux.follow_linux();
        [linux, own].into_iter().for_each(|process| WAITING.lock().add(process));
        assert!(next() == Some(own) && next().is_none());
        [linux, own].into_iter().for_each(tests::end);
    }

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
