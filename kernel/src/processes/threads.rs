use alloc::boxed::Box;
use core::ffi::{c_int, c_long, c_ulong, c_void};

use capi::export;

use super::Process;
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
    // SAFETY: `start` below passes a box, and only to this task.
    let mut start = *unsafe { Box::from_raw(start.cast::<registers>()) };
    // SAFETY: these are the registers of a program, which its system call checked.
    unsafe { iret_to_user(&raw mut start) }
}

fn running() -> &'static mut Task {
    // SAFETY: the running task stays while it runs, and these callers only use fields that it alone changes.
    unsafe { &mut *task::current() }
}

fn place_of(process: Process, thread: *mut Task) -> Option<usize> {
    process.get(|program| program.thr.iter().position(|&place| place == thread))
}

/// The thread has ended, and `ADDING` is locked.
fn take_away(process: Process, thread: *mut Task) {
    if let Some(place) = place_of(process, thread) {
        process.set(|program| program.thr[place] = core::ptr::null_mut());
        // SAFETY: it has ended, and nobody can find it any more.
        unsafe { free(thread) };
    }
}

/// Most programs never join their threads, so the place of one that has ended is used again.
fn find_place(process: Process) -> Option<usize> {
    let find_free = || place_of(process, core::ptr::null_mut());
    find_free().or_else(|| {
        // SAFETY: as in `join`.
        let ended = process.threads().find(|&thread| unsafe { task::has_ended(thread) })?;
        take_away(process, ended);
        find_free()
    })
}

/// `prepare` changes the thread before it runs.
fn start(process: Process, mut start: registers, prepare: impl FnOnce(&mut Task)) -> Option<c_int> {
    let _turn = ADDING.lock();
    let Some(place) = find_place(process) else {
        log!("[app] pid {} has no place for another thread", process.id());
        return None;
    };
    (start.rax, start.rflags) = (0, start.rflags | INTERRUPTS_ON);
    let start = Box::into_raw(Box::new(start));
    let plan = Plan {
        root: process.get(|program| program.cr3),
        program: process.as_ptr().cast(),
        stack_size: STACK_SIZE,
        starts_stopped: true,
        ..Plan::KERNEL
    };
    // SAFETY: the entry takes this box.
    let Some(new) = (unsafe { create(enter_program, start.cast(), plan).as_mut() }) else {
        // SAFETY: no task has it.
        drop(unsafe { Box::from_raw(start) });
        return None;
    };
    prepare(new);
    let id = new.id;
    process.set(|program| program.thr[place] = new);
    task::resume(new);
    Some(id)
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
