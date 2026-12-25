use alloc::boxed::Box;
use core::ffi::{c_int, c_long, c_ulong, c_void};
use core::ptr::null_mut;
use core::sync::atomic::Ordering::*;

use capi::export;

use super::{Process, TASKS_STAY};
use crate::bindings::registers;
use crate::lock::{TaskLock, with_interrupts};
use crate::task::new::{Plan, create, free};
use crate::task::{self, Task};
use crate::{futex, log, user};

const STACK_SIZE: u64 = 256 * 1024;
const INTERRUPTS_ON: u64 = 1 << 9;

const OWNER_DIED: u32 = 0x4000_0000;
const OWNER: u32 = 0x3FFF_FFFF;
const MOST_HELD: usize = 8;

/// From the search for a place to its use, so that two threads that start others at once never choose the same one.
static ADDING: TaskLock<()> = TaskLock::new(());

unsafe extern "C" {
    fn iret_to_user(registers: *mut registers) -> !;
}

unsafe extern "C" fn enter_program(start: *mut c_void) {
    // SAFETY: `add_task` passes a box, and only to this task.
    let mut start = *unsafe { Box::from_raw(start.cast::<registers>()) };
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
        set_place(process, place, null_mut());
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
pub fn add_task(process: Process, start: registers) -> Option<&'static mut Task> {
    let start = Box::into_raw(Box::new(registers { rflags: start.rflags | INTERRUPTS_ON, ..start }));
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
    new
}

/// `prepare` changes the thread before it runs.
fn start(process: Process, start: registers, prepare: impl FnOnce(&mut Task)) -> Option<c_int> {
    let _turn = ADDING.lock();
    if process.has_ended() || running().stop_pending != 0 {
        return None;
    }
    let Some(place) = find_free_place(process) else {
        log!("[app] pid {} has no place for another thread", process.id());
        return None;
    };
    let new = add_task(process, registers { rax: 0, ..start })?;
    prepare(new);
    let id = new.id;
    set_place(process, place, new);
    task::resume(new);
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
pub fn are_others_gone(process: Process) -> bool {
    let _turn = ADDING.lock();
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

/// The others are gone.
pub fn free_others(process: Process) {
    let _turn = ADDING.lock();
    let own = task::current();
    for place in process.0.threads.iter().chain([&process.0.main]) {
        let taken = {
            let _tasks_stay = TASKS_STAY.lock();
            if place.load(Acquire) == own { null_mut() } else { place.swap(null_mut(), AcqRel) }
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
    }
}

fn release_held_locks(process: Process, own: &Task) -> Option<()> {
    let mut list = [0; 1 + MOST_HELD];
    (own.robust != 0 && user::read_words(own.robust, &mut list)).then_some(())?;
    let [count, held @ ..] = list;
    let count = (count as u32).cast_signed().clamp(0, MOST_HELD as i32) as usize;
    for &address in &held[..count] {
        let mut word = [0; 4];
        if !user::read(address, &mut word) {
            continue;
        }
        let value = u32::from_ne_bytes(word);
        if value & OWNER == own.id.cast_unsigned() && user::write(address, &(value | OWNER_DIED).to_ne_bytes()) {
            futex::wake(process, address, 1);
        }
    }
    Some(())
}

fn exit() -> ! {
    let own = running();
    futex::forget(own);
    if let Some(process) = Process::current() {
        release_held_locks(process, own);
        if own.clear_child_tid != 0 {
            futex::clear_and_wake(process, own.clear_child_tid);
        }
    }
    task::exit()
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

export! {
    fn app_thread_exit() { exit() }
    fn app_gettid() -> c_int { task::id() }
    fn app_set_tid_address(address: u64) -> c_long {
        running().clear_child_tid = address;
        task::id().into()
    }
    fn app_is_main_thread() -> c_int {
        Process::current().is_none_or(|process| process.main_task() == task::current()).into()
    }
    fn app_join(id: c_int) -> c_long { Process::current().and_then(|process| join(process, id)).map_or(-1, |()| 0) }
}

export! {
    unsafe fn app_clone(caller: *mut registers, function: u64, stack: u64, argument: u64) -> c_long {
        let Some(process) = Process::current().filter(|_| function != 0 && stack != 0) else { return -1 };
        let registers = registers { rip: function, rsp: stack, rdi: argument, ..caller.read() };
        start(process, registers, |_| {}).map_or(-1, c_long::from)
    }
    unsafe fn app_clone_linux(
        caller: *mut registers, flags: c_ulong, stack: u64, id_for_parent: u64, id_for_child: u64, thread_pointer: u64,
    ) -> c_long {
        const SET_THREAD_POINTER: c_ulong = 0x8_0000;
        const TELL_PARENT: c_ulong = 0x10_0000;
        const CLEAR_AT_EXIT: c_ulong = 0x20_0000;
        const TELL_CHILD: c_ulong = 0x100_0000;
        let Some(process) = Process::current().filter(|_| stack != 0) else { return -1 };
        let registers = registers { rsp: stack, ..caller.read() };
        let prepare = |new: &mut Task| {
            new.fs_base = if flags & SET_THREAD_POINTER != 0 { thread_pointer } else { running().fs_base };
            new.clear_child_tid = if flags & CLEAR_AT_EXIT != 0 { id_for_child } else { 0 };
            let id = new.id.to_ne_bytes();
            for (flag, address) in [(TELL_CHILD, id_for_child), (TELL_PARENT, id_for_parent)] {
                if flags & flag != 0 {
                    user::write(address, &id);
                }
            }
        };
        start(process, registers, prepare).map_or(-1, c_long::from)
    }
}
