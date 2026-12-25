use core::ffi::c_long;
use core::sync::atomic::Ordering::*;

use capi::export;

use super::limits::{self, Limit};
use super::{Process, Stage, end, names, rights, threads, waiting_windows};
use crate::bindings::registers;
use crate::files::directory;
use crate::lock::with_interrupts;
use crate::task::{self, Task};
use crate::{descriptors, mappings, signals, window};

fn copy(child: Process, parent: Process) -> Option<()> {
    child.start_anew();
    mappings::image::fork(child, parent)?;
    descriptors::fork(child, parent)?;
    rights::fork(child, parent)?;
    limits::fork(child, parent);
    signals::fork(child, parent);
    window::take_color(child, parent);
    names(child).fork(names(parent));
    directory::inherit(child);
    let (own, of) = (child.0, parent.0);
    own.is_linux.store(of.is_linux.load(Relaxed), Relaxed);
    for (number, from) in [(&own.group, &of.group), (&own.session, &of.session), (&own.namespace, &of.namespace)] {
        number.store(from.load(Relaxed), Relaxed);
    }
    for (number, from) in [(&own.heap_end, &of.heap_end), (&own.entry, &of.entry)] {
        number.store(from.load(Relaxed), Relaxed);
    }
    own.shown_in.store(of.shown_in.load(Relaxed), Relaxed);
    own.parent.store(parent.id(), Relaxed);
    Some(())
}

fn add_task(child: Process, start: registers) -> Option<&'static mut Task> {
    let new = threads::add_task(child, start)?;
    // SAFETY: the running task stays while it runs.
    let own = unsafe { &*task::current() };
    (new.sig_blocked, new.fs_base, new.robust) = (own.sig_blocked, own.fs_base, own.robust);
    task::float_state::copy_own(new);
    Some(new)
}

fn fork(parent: Process, start: registers, waits: bool) -> Option<c_long> {
    let children = parent.children().filter(|child| !child.has_ended()).count() as u64;
    (children < limits::get(parent, Limit::Processes)).then_some(())?;
    let child = Process::claim()?;
    let Some(task) = copy(child, parent).and_then(|()| add_task(child, start)) else {
        end::release(child);
        child.set_stage(Stage::Free);
        return None;
    };
    let id = child.id();
    child.0.holds_parent.store(waits, Release);
    child.live(task);
    waiting_windows::add(child);
    if waits {
        const LOOK_AGAIN_MS: u64 = 1;
        while child.id() == id && !child.has_ended() && child.0.holds_parent.load(Acquire) {
            with_interrupts(|| task::sleep_ms(LOOK_AGAIN_MS));
        }
    }
    Some(id.into())
}

pub fn fork_here(process: Process, caller: &registers) -> Option<c_long> {
    fork(process, registers { rax: 0, ..*caller }, false)
}

export! {
    unsafe fn app_fork(caller: *mut registers) -> c_long { app_fork_at(caller, 0) }
    unsafe fn app_fork_at(caller: *mut registers, stack: u64) -> c_long { fork_for_c(caller, stack, false) }
    unsafe fn app_vfork_at(caller: *mut registers, stack: u64) -> c_long { fork_for_c(caller, stack, true) }
}

unsafe fn fork_for_c(caller: *mut registers, stack: u64, waits: bool) -> c_long {
    // SAFETY: passed on to the caller, whose registers these are.
    let start = registers { rax: 0, ..unsafe { caller.read() } };
    let rsp = if stack == 0 { start.rsp } else { stack };
    Process::current().and_then(|parent| fork(parent, registers { rsp, ..start }, waits)).unwrap_or(-1)
}
