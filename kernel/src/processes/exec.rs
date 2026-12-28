use alloc::vec::Vec;
use core::sync::atomic::Ordering::*;

use super::identity::{self, Identity};
use super::load::{self, File, Loaded};
use super::names::ROOM_FOR_ARGUMENT;
use super::{MOST, Process, embedded, names, screen, threads, tracees, wait};
use crate::cpu::Registers;
use crate::lock::Lock;
use crate::memory::space;
use crate::{descriptors, signals, task, window};

pub fn first_registers(loaded: &Loaded) -> Registers {
    const CODE: u64 = 0x1B;
    const DATA: u64 = 0x23;
    const FLAGS: u64 = 0x202;
    // SAFETY: the registers are plain numbers.
    let zeros = unsafe { core::mem::zeroed::<Registers>() };
    Registers { rip: loaded.entry, rsp: loaded.stack, rflags: FLAGS, cs: CODE, ss: DATA, ..zeros }
}

/// Not on the stack, because another thread can end this one while it waits for the others.
static NEXT: [Lock<Option<Loaded>>; MOST] = [const { Lock::new(None) }; MOST];

pub fn forget(process: Process) {
    let next = NEXT[process.slot()].lock().take();
    drop(next);
}

fn end_others(process: Process) {
    let id = task::id();
    threads::stop_others(process);
    wait::wait_for_threads(process);
    threads::release_all_locks(process);
    threads::free_others(process);
    threads::become_main(process);
    tracees::threads_end(process, id);
}

/// The new program is complete, so nothing can fail once the old one is gone.
fn replace(process: Process, loaded: Loaded, caller: &mut Registers, is_linux: bool) -> Option<()> {
    *NEXT[process.slot()].lock() = Some(loaded);
    end_others(process);
    let loaded = NEXT[process.slot()].lock().take()?;
    *caller = first_registers(&loaded);
    process.0.entry.store(loaded.entry, Relaxed);
    process.0.first_stack.store(loaded.stack, Relaxed);
    process.0.is_linux.store(is_linux, Relaxed);
    process.start_heap(loaded.heap_start);
    let old_root = loaded.memory.give_to(process);
    task::change_tables(process.root());
    process.wait_for_visitors();
    space::destroy(old_root);
    process.release_parent();
    signals::start(process);
    signals::start_task();
    task::watchpoints::forget_own();
    task::thread_pointer::change_second(0)?;
    screen::forget(process);
    descriptors::end_at_exec(process);
    window::clear(process);
    Some(())
}

pub fn native(process: Process, name: &[u8], argument: &[u8], caller: &mut Registers) -> Option<()> {
    let program = embedded::find(name).filter(|_| argument.len() < ROOM_FOR_ARGUMENT)?;
    replace(process, load::native(program.image())?, caller, false)?;
    names(process).change(program.title(), name, argument);
    Some(())
}

/// The texts are freed before the wait for the other threads, because one of those can end this one meanwhile.
pub fn linux(
    process: Process,
    who: Identity,
    [title, path]: [&[u8]; 2],
    arguments: Vec<Vec<u8>>,
    variables: Vec<Vec<u8>>,
    caller: &mut Registers,
) -> Option<()> {
    let loaded = load::linux(&File::open(path)?, &who, &slices(&arguments)?, &slices(&variables)?)?;
    drop((arguments, variables));
    replace(process, loaded, caller, true)?;
    identity::set(process, who);
    names(process).change(title, path, b"");
    task::rename(b"");
    process.0.runs_program_of_parent.store(false, Relaxed);
    Some(())
}

fn slices(texts: &[Vec<u8>]) -> Option<Vec<&[u8]>> {
    let mut slices = Vec::new();
    slices.try_reserve_exact(texts.len()).ok()?;
    slices.extend(texts.iter().map(Vec::as_slice));
    Some(slices)
}
