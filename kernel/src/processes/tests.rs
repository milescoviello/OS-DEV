use std::sync::{MutexGuard, PoisonError};

use super::*;
use crate::processes::identity::Identity;
use crate::processes::stack::{Facts, build};

pub fn take_turn() -> MutexGuard<'static, ()> {
    crate::cpu::TEST_TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn start(id: c_int) -> Process {
    let process = Process::claim().unwrap();
    process.0.reset(id);
    process.set_stage(Stage::Alive);
    process
}

impl Process {
    pub fn follow_linux(self) {
        self.0.is_linux.store(true, Relaxed);
    }
}

pub fn end(process: Process) {
    process.set_stage(Stage::Free);
}

/// Tests that take no turns look at the running task too, so it is never freed.
pub struct Running(&'static mut Task);

impl Running {
    pub fn new() -> Self {
        // SAFETY: a task is plain data, and all zeroes is one that does nothing.
        let task: Box<Task> = Box::new(unsafe { core::mem::zeroed() });
        let task = Box::leak(task);
        task::set_current(task);
        Self(task)
    }

    pub fn run_as(&mut self, process: Process) {
        self.0.proc_ = process.as_ptr().cast();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        task::set_current(null_mut());
    }
}

fn word(stack: &[u8], start: u64, address: u64) -> u64 {
    let at = (address - start) as usize;
    u64::from_le_bytes(stack[at..at + 8].try_into().unwrap())
}

fn text(stack: &[u8], start: u64, address: u64) -> &[u8] {
    stack[(address - start) as usize..].split(|&byte| byte == 0).next().unwrap()
}

#[test]
fn a_linux_program_finds_its_arguments_and_facts() {
    const END: u64 = 0x5100_1000;
    let facts = Facts {
        headers: 0x4000_0040,
        header_size: 56,
        header_count: 9,
        base: 0xB000_0000,
        entry: 77,
        random: [5; 16],
        who: &Identity::ROOT,
    };
    for count in 0..5 {
        let arguments = &[&b"/bin/sh"[..], b"-c", b"", b"echo a b", b"x"][..count];
        let variables = [&b"PATH=/bin"[..], b"EMPTY="];
        let stack = build(END, arguments, &variables, &facts).unwrap();
        let start = END - stack.len() as u64;
        assert_eq!(start % 16, 0);
        assert_eq!(word(&stack, start, start), count as u64);
        let mut at = start + 8;
        let mut texts = |expected: &[&[u8]]| {
            for expected in expected {
                assert_eq!(text(&stack, start, word(&stack, start, at)), *expected);
                at += 8;
            }
            assert_eq!(word(&stack, start, at), 0);
            at += 8;
        };
        texts(arguments);
        texts(&variables);
        let find = |wanted| {
            let pairs = (at..).step_by(16).map(|at| [at, at + 8].map(|at| word(&stack, start, at)));
            pairs.take_while(|[number, _]| *number != 0).find(|[number, _]| *number == wanted).map(|[_, value]| value)
        };
        assert_eq!([3, 4, 5, 7, 9, 6].map(find), [0x4000_0040, 56, 9, 0xB000_0000, 77, 4096].map(Some));
        assert_eq!(stack[(find(25).unwrap() - start) as usize..][..16], [5; 16]);
        assert_eq!(find(31), Some(if count == 0 { 0 } else { word(&stack, start, start + 8) }));
    }
}

#[test]
fn only_one_caller_takes_each_step() {
    let _turn = take_turn();
    let process = Process::claim().unwrap();
    assert!(Process::find(process.id()).is_none());
    process.set_stage(Stage::Alive);
    assert!(Process::find(process.id()) == Some(process));
    assert!(Process::of(process.as_ptr()) == Some(process));
    assert!(process.advance(Stage::Alive, Stage::Ended) && !process.advance(Stage::Alive, Stage::Ended));
    assert!(process.advance(Stage::Ended, Stage::Leaving) && !process.advance(Stage::Ended, Stage::Leaving));
    assert!(process.is_used() && process.has_ended() && !process.is_zombie());
    process.set_stage(Stage::Free);
}

#[test]
fn only_an_ended_process_loses_its_threads() {
    let _turn = take_turn();
    let process = start(71);
    // SAFETY: as in `Running::new`.
    let mut thread: Task = unsafe { core::mem::zeroed() };
    let place = &raw mut thread;
    process.0.main.store(place, Release);
    // SAFETY: no other test has this process or its thread.
    let state = || unsafe { ((*place).state, (*place).stop_pending) };
    let before = state();
    assert!(!threads::are_gone(process) && !threads::leave(process) && state() == before);
    process.set_stage(Stage::Ended);
    assert!(!threads::are_gone(process) && state() != before);
    process.0.main.store(null_mut(), Release);
    assert!(threads::are_gone(process) && threads::leave(process) && !threads::leave(process));
    end(process);
}

#[test]
fn a_child_is_named_after_its_parent() {
    let _turn = take_turn();
    let [parent, child] = [0, 1].map(|_| Process::claim().unwrap());
    names(parent).start();
    names(parent).change(b"a program with a long title", b"/a", b"argument");
    names(child).fork(names(parent));
    assert_eq!(&*names(parent).title.get(), b"a program with a long t");
    assert_eq!(&*names(child).title.get(), b"a program with a (fork)");
    assert_eq!(&*names(child).argument.get(), b"argument");
    assert_eq!(&*names(child).directory.get(), b"/");
    for (name, expected) in
        [("/disk2/a/../b", "/disk2/b"), ("c", "/disk2/b/c"), ("../..", "/disk2"), ("..", "/"), ("..", "/"), ("x", "/x")]
    {
        names::enter_directory(child, name.as_bytes()).unwrap();
        assert_eq!(&*names(child).directory.get(), expected.as_bytes());
    }
    [parent, child].into_iter().for_each(|process| process.set_stage(Stage::Free));
}
