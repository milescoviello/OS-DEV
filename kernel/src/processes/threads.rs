use alloc::boxed::Box;
use core::ffi::{c_int, c_long, c_void};
use core::ptr::null_mut;
use core::sync::atomic::Ordering::*;

use super::usage::Used;
use super::{Process, Stage, TASKS_STAY, held_locks, next_id, tracees};
use crate::cpu::Registers;
use crate::linux_calls::filters;
use crate::lock::{TaskLock, with_interrupts};
use crate::task::new::{Plan, create, free};
use crate::task::thread_pointer;
use crate::task::{self, Task};
use crate::{futex, log, signals, user};

const STACK_SIZE: u64 = 128 * 1024;
const INTERRUPTS_ON: u64 = 1 << 9;

/// From the search for a place to its use, so that two threads that start others at once never choose the same one.
static ADDING: TaskLock<()> = TaskLock::new(());

unsafe extern "C" {
    fn iret_to_user(registers: *mut Registers) -> !;
}

unsafe extern "C" fn enter_program(start: *mut c_void) {
    // SAFETY: `add_task` passes a box, and only to this task.
    let mut start = *unsafe { Box::from_raw(start.cast::<Registers>()) };
    if tracees::is_traced() {
        signals::deliver_pending(&mut start);
    }
    // SAFETY: these are the registers of a program, which its system call checked.
    unsafe { iret_to_user(&raw mut start) }
}

fn running() -> &'static mut Task {
    // SAFETY: the running task stays while it runs, and these callers only use fields that it alone changes.
    unsafe { &mut *task::current() }
}

fn find_place(process: Process, thread: *mut Task) -> Option<usize> {
    process.0.threads.iter().position(|place| place.load(Acquire) == thread)
}

fn set_place(process: Process, place: usize, thread: *mut Task) {
    let _tasks_stay = TASKS_STAY.lock();
    process.0.threads[place].store(thread, Release);
}

/// The thread has ended, and `ADDING` is locked.
fn take_away(process: Process, thread: *mut Task) {
    if let Some(place) = find_place(process, thread) {
        {
            let _tasks_stay = TASKS_STAY.lock();
            // SAFETY: it is freed below.
            process.0.used_by_ended_threads.add(Used::by(unsafe { &*thread }));
            process.0.threads[place].store(null_mut(), Release);
        }
        // SAFETY: it has ended, and nobody can find it any more.
        unsafe { free(thread) };
    }
}

/// Most programs never join their threads, so the place of one that has ended is used again.
fn find_free_place(process: Process) -> Option<usize> {
    find_place(process, null_mut()).or_else(|| {
        // SAFETY: as in `join`.
        let ended = process.threads().find(|&thread| unsafe { task::has_ended(thread) })?;
        take_away(process, ended);
        find_place(process, null_mut())
    })
}

/// The task waits for `resume`.
pub fn add_task(process: Process, start: Registers) -> Option<&'static mut Task> {
    let start = Box::into_raw(Box::new(Registers { rflags: start.rflags | INTERRUPTS_ON, ..start }));
    let plan = Plan {
        root: process.root(),
        program: process.as_ptr().cast(),
        stack_size: STACK_SIZE,
        starts_stopped: true,
        ..Plan::KERNEL
    };
    // SAFETY: the entry takes this box.
    let new = unsafe { create(enter_program, start.cast(), plan).as_mut() };
    if new.is_none() {
        // SAFETY: no task has it.
        drop(unsafe { Box::from_raw(start) });
    }
    let new = new?;
    if filters::inherit(task::current(), new).is_none() {
        // SAFETY: the task has not started, and nobody else knows it or the box.
        unsafe {
            free(new);
            drop(Box::from_raw(start));
        }
        return None;
    }
    new.set_nice(task::nice());
    Some(new)
}

/// `prepare` changes the thread before it runs.
fn start(process: Process, start: Registers, prepare: impl FnOnce(&mut Task)) -> Option<c_int> {
    let _turn = ADDING.lock();
    if process.has_ended() || running().stop_pending != 0 {
        return None;
    }
    let Some(place) = find_free_place(process) else {
        log!("[app] pid {} has no place for another thread", process.id());
        return None;
    };
    let new = add_task(process, Registers { rax: 0, ..start })?;
    let id = next_id();
    new.id = id;
    prepare(new);
    tracees::inherit(process, new);
    set_place(process, place, new);
    if !process.is_stopped() {
        task::resume(new);
    }
    Some(id)
}

fn others(process: Process) -> impl Iterator<Item = *mut Task> {
    let own = task::current();
    process.tasks().filter(move |&task| task != own)
}

/// Those that are in the kernel end on their way out.
pub fn stop_others(process: Process) {
    let _turn = ADDING.lock();
    for task in others(process) {
        futex::forget(task);
        // SAFETY: a task leaves the table before it is freed, and that takes the same lock.
        unsafe { task::stop(task) };
    }
}

/// A signal can have let a task go on after it was stopped. One that is in the kernel is left alone, because it may
/// just be giving back what the process had.
fn stop_the_rest(process: Process) -> bool {
    let mut are_gone = true;
    for task in others(process) {
        // SAFETY: as in `stop_others`.
        unsafe {
            if !task::is_gone(task) {
                are_gone = false;
                if (*task).in_kernel == 0 {
                    task::stop(task);
                }
            }
        }
    }
    are_gone
}

pub fn are_others_gone(own: Process) -> bool {
    let _turn = ADDING.lock();
    stop_the_rest(own)
}

/// Whoever cleans up first frees the place, and the next program in it must not lose its threads.
pub fn are_gone(process: Process) -> bool {
    let _turn = ADDING.lock();
    process.is_at(Stage::Ended) && stop_the_rest(process)
}

pub fn leave(process: Process) -> bool {
    let _turn = ADDING.lock();
    process.is_at(Stage::Ended) && stop_the_rest(process) && process.advance(Stage::Ended, Stage::Leaving)
}

pub fn for_each(process: Process, run: impl FnMut(*mut Task) -> Option<()>) -> Option<()> {
    let _turn = ADDING.lock();
    process.tasks().try_for_each(run)
}

pub fn release_all_locks(process: Process) {
    let _turn = ADDING.lock();
    for task in process.tasks() {
        // SAFETY: as in `stop_others`.
        let (id, list) = unsafe { ((*task).id, core::mem::take(&mut (*task).robust)) };
        held_locks::release(process, id, list);
    }
}

/// The others are gone.
pub fn free_others(process: Process) {
    let _turn = ADDING.lock();
    let own = task::current();
    for place in process.0.threads.iter().chain([&process.0.main]) {
        let taken = {
            let _tasks_stay = TASKS_STAY.lock();
            let taken = if place.load(Acquire) == own { null_mut() } else { place.swap(null_mut(), AcqRel) };
            // SAFETY: it is freed below.
            if let Some(taken) = unsafe { taken.as_ref() } {
                process.0.used_by_ended_threads.add(Used::by(taken));
            }
            taken
        };
        if !taken.is_null() {
            // SAFETY: it does not run any more, and nobody can find it.
            unsafe { task::free_gone(taken) };
        }
    }
}

pub fn become_main(process: Process) {
    let _turn = ADDING.lock();
    let own = task::current();
    if let Some(place) = find_place(process, own) {
        set_place(process, place, null_mut());
        process.0.main.store(own, Release);
        running().id = process.id();
        running().clear_child_tid = 0;
    }
}

fn let_go(process: Process) {
    signals::thread_ends(process);
    let own = running();
    held_locks::release(process, own.id, own.robust);
    if own.clear_child_tid != 0 {
        futex::clear_and_wake(process, own.clear_child_tid);
    }
}

pub fn exit_with(code: c_int) -> ! {
    if let Some(process) = Process::current() {
        process.0.exit_code.store(code, Relaxed);
    }
    exit()
}

pub fn exit() -> ! {
    futex::forget(running());
    if let Some(process) = Process::current() {
        let_go(process);
        process.wake();
    }
    task::exit()
}

/// The first thread is the process for everybody else, so it stays until the others have ended. The code of the last one
/// counts.
pub fn end_first(process: Process, code: c_int) -> c_int {
    const LOOK_AGAIN_MS: u64 = 20;
    process.0.exit_code.store(code, Relaxed);
    let_go(process);
    while process.has_more_threads() && !process.is_ending() {
        with_interrupts(|| task::sleep_until_woken(LOOK_AGAIN_MS));
    }
    process.0.exit_code.load(Relaxed)
}

fn join(process: Process, id: c_int) -> Option<()> {
    const LOOK_AGAIN_MS: u64 = 5;
    loop {
        {
            let _turn = ADDING.lock();
            // SAFETY: the process holds its threads until they are joined or replaced, which takes this lock.
            let thread = process.threads().find(|&thread| unsafe { (*thread).id } == id)?;
            // SAFETY: as above.
            if unsafe { task::has_ended(thread) } {
                take_away(process, thread);
                return Some(());
            }
        }
        with_interrupts(|| task::sleep_ms(LOOK_AGAIN_MS));
    }
}

pub fn start_native(process: Process, caller: &Registers, function: u64, stack: u64, argument: u64) -> Option<c_int> {
    (function != 0 && stack != 0).then_some(())?;
    start(process, Registers { rip: function, rsp: stack, rdi: argument, ..*caller }, |_| {})
}

pub fn join_own(id: c_int) -> c_long {
    Process::current().and_then(|process| join(process, id)).map_or(-1, |()| 0)
}

pub fn thread_exit() {
    exit()
}

pub fn set_tid_address(address: u64) -> c_long {
    running().clear_child_tid = address;
    task::id().into()
}

pub struct NewThread {
    pub flags: u64,
    pub stack: u64,
    pub id_for_parent: u64,
    pub id_for_child: u64,
    pub thread_pointer: u64,
    pub descriptor_for_parent: u64,
    pub signal_at_end: i32,
}

pub const SHARE_MEMORY: u64 = 0x100;

impl NewThread {
    pub fn has_its_starter_as_brother(&self) -> bool {
        const SAME_PARENT: u64 = 0x8000;
        self.has(SAME_PARENT)
    }

    fn has(&self, flag: u64) -> bool {
        self.flags & flag != 0
    }

    pub fn shares_memory(&self) -> bool {
        self.has(SHARE_MEMORY)
    }

    pub fn place_in_parent(&self) -> Option<u64> {
        const TELL_PARENT: u64 = 0x10_0000;
        self.has(TELL_PARENT).then_some(self.id_for_parent)
    }

    pub fn place_in_child(&self) -> Option<u64> {
        const TELL_CHILD: u64 = 0x100_0000;
        self.has(TELL_CHILD).then_some(self.id_for_child)
    }

    pub fn place_for_descriptor(&self) -> Option<u64> {
        const OPEN_CHILD: u64 = 0x1000;
        self.has(OPEN_CHILD).then_some(self.descriptor_for_parent)
    }

    pub fn place_to_clear(&self) -> u64 {
        const CLEAR_AT_EXIT: u64 = 0x20_0000;
        if self.has(CLEAR_AT_EXIT) { self.id_for_child } else { 0 }
    }
}

pub fn start_linux(process: Process, caller: &Registers, new: &NewThread) -> Option<c_int> {
    const SET_THREAD_POINTER: u64 = 0x8_0000;
    thread_pointer::is_allowed(new.thread_pointer).then_some(())?;
    start(process, Registers { rsp: new.stack, ..*caller }, |task| {
        task.gs_base = running().gs_base;
        task.fs_base = if new.has(SET_THREAD_POINTER) { new.thread_pointer } else { running().fs_base };
        task.clear_child_tid = new.place_to_clear();
        for place in [new.place_in_child(), new.place_in_parent()].into_iter().flatten() {
            user::write(place, &task.id.to_ne_bytes());
        }
    })
}
