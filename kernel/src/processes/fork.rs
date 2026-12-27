use core::ffi::c_long;
use core::sync::atomic::Ordering::*;

use super::limits::{self, Limit};
use super::{Process, Stage, end, names, rights, threads, tracees, wait, waiting_windows};
use crate::cpu::Registers;
use crate::files::directory;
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
    own.runs_program_of_parent.store(true, Relaxed);
    for (number, from) in [
        (&own.group, &of.group),
        (&own.session, &of.session),
        (&own.terminal, &of.terminal),
        (&own.namespace, &of.namespace),
    ] {
        number.store(from.load(Relaxed), Relaxed);
    }
    own.umask.store(of.umask.load(Relaxed), Relaxed);
    child.set_personality(parent.personality());
    for (number, from) in [(&own.heap_end, &of.heap_end), (&own.entry, &of.entry), (&own.first_stack, &of.first_stack)]
    {
        number.store(from.load(Relaxed), Relaxed);
    }
    own.shown_in.store(of.shown_in.load(Relaxed), Relaxed);
    own.parent.store(parent.id(), Relaxed);
    Some(())
}

fn add_task(child: Process, start: Registers) -> Option<&'static mut Task> {
    let new = threads::add_task(child, start)?;
    // SAFETY: the running task stays while it runs.
    let own = unsafe { &*task::current() };
    (new.sig_blocked, new.robust) = (own.sig_blocked, own.robust);
    (new.fs_base, new.gs_base) = (own.fs_base, own.gs_base);
    (new.sig_alt_base, new.sig_alt_size) = (own.sig_alt_base, own.sig_alt_size);
    task::float_state::copy_own(new);
    Some(new)
}

fn fork(parent: Process, start: Registers, waits_at: Option<u64>) -> Option<c_long> {
    let children = parent.children().filter(|child| !child.has_ended()).count() as u64;
    (children < limits::get(parent, Limit::Processes)).then_some(())?;
    let child = Process::claim()?;
    let Some(task) = copy(child, parent).and_then(|()| add_task(child, start)) else {
        end::release(child);
        child.set_stage(Stage::Free);
        return None;
    };
    let id = child.id();
    child.0.stack_of_parent.store(waits_at.unwrap_or(0), Relaxed);
    child.0.holds_parent.store(waits_at.is_some(), Release);
    child.live(task);
    waiting_windows::add(child);
    tracees::show_child(id);
    if waits_at.is_some() {
        wait::wait_for_release(parent, child);
        child.give_back_stack();
        tracees::show_end_of_wait(id);
    }
    Some(id.into())
}

pub fn fork_here(process: Process, caller: &Registers) -> Option<c_long> {
    fork_at(process, caller, caller.rsp, false)
}

pub fn fork_at(process: Process, caller: &Registers, stack: u64, waits: bool) -> Option<c_long> {
    fork(process, Registers { rax: 0, rsp: stack, ..*caller }, waits.then_some(caller.rsp))
}
