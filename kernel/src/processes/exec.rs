use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int, c_long};
use core::sync::atomic::Ordering::*;

use capi::export;
use capi::memory::text;

use super::load::{self, File, Loaded};
use super::{MOST, Process, embedded, names, screen, threads};
use crate::bindings::registers;
use crate::lock::{Lock, with_interrupts};
use crate::memory::space;
use crate::{descriptors, signals, task, window};

const MOST_TEXTS: c_int = 512;

pub fn first_registers(loaded: &Loaded) -> registers {
    const CODE: u64 = 0x1B;
    const DATA: u64 = 0x23;
    const FLAGS: u64 = 0x202;
    // SAFETY: the registers are plain numbers.
    let zeros = unsafe { core::mem::zeroed::<registers>() };
    registers { rip: loaded.entry, rsp: loaded.stack, rflags: FLAGS, cs: CODE, ss: DATA, ..zeros }
}

/// Not on the stack, because another thread can end this one while it waits for the others.
static NEXT: [Lock<Option<Loaded>>; MOST] = [const { Lock::new(None) }; MOST];

pub fn forget(process: Process) {
    let next = NEXT[process.slot()].lock().take();
    drop(next);
}

fn end_others(process: Process) {
    const LOOK_AGAIN_MS: u64 = 1;
    threads::stop_others(process);
    while !threads::are_others_gone(process) {
        with_interrupts(|| task::sleep_ms(LOOK_AGAIN_MS));
    }
    threads::free_others(process);
    threads::become_main(process);
}

/// The new program is complete, so nothing can fail once the old one is gone.
fn replace(process: Process, loaded: Loaded, caller: &mut registers) -> Option<()> {
    *NEXT[process.slot()].lock() = Some(loaded);
    end_others(process);
    let loaded = NEXT[process.slot()].lock().take()?;
    *caller = first_registers(&loaded);
    process.0.entry.store(loaded.entry, Relaxed);
    let old_root = loaded.memory.give_to(process);
    process.set_heap_end(0);
    task::change_tables(process.root());
    space::destroy(old_root);
    process.release_parent();
    signals::start(process);
    signals::start_task();
    screen::forget(process);
    descriptors::end_at_exec(process);
    window::clear(process);
    Some(())
}

pub fn native(process: Process, name: &[u8], argument: &[u8], caller: &mut registers) -> Option<()> {
    let program = embedded::find(name)?;
    replace(process, load::native(program.image())?, caller)?;
    names(process).change(program.title(), name, argument);
    Some(())
}

fn linux(
    process: Process,
    path: &[u8],
    arguments: &[&[u8]],
    variables: &[&[u8]],
    caller: &mut registers,
) -> Option<()> {
    let loaded = load::linux(&File::open(path)?, arguments, variables)?;
    replace(process, loaded, caller)?;
    names(process).change(path, path, b"");
    process.0.is_linux.store(true, Relaxed);
    Some(())
}

/// # Safety
/// `list` is null, ends with null or has `most` texts. Those are C strings that stay.
pub unsafe fn texts<'a>(list: *const *const c_char, most: c_int) -> Option<Vec<&'a [u8]>> {
    let most = if list.is_null() { 0 } else { usize::try_from(most).ok()? };
    let mut texts = Vec::new();
    texts.try_reserve(most).ok()?;
    for index in 0..most {
        // SAFETY: passed on to the caller.
        let text = unsafe { list.add(index).read() };
        if text.is_null() {
            break;
        }
        // SAFETY: as above.
        texts.push(unsafe { CStr::from_ptr(text) }.to_bytes());
    }
    Some(texts)
}

fn status(done: Option<()>) -> c_long {
    if done.is_some() { 0 } else { -1 }
}

export! {
    unsafe fn app_execve_linux(
        caller: *mut registers, path: *const c_char, arguments: *const *const c_char, variables: *const *const c_char,
    ) -> c_long {
        let Some(process) = Process::current() else { return -1 };
        let [arguments, variables] = [arguments, variables].map(|list| texts(list, MOST_TEXTS));
        let (Some(arguments), Some(variables)) = (arguments, variables) else { return -1 };
        status(linux(process, text(path), &arguments, &variables, &mut *caller))
    }
}
