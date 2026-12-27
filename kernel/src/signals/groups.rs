use core::ffi::c_int;
use core::sync::atomic::{AtomicI32, Ordering::Relaxed};

use super::Signal;
use super::send::send_or_end;
use crate::processes::Process;

/// The one that keys like Ctrl+C reach.
static FOREGROUND: AtomicI32 = AtomicI32::new(0);

pub fn foreground() -> Option<c_int> {
    Some(FOREGROUND.load(Relaxed)).filter(|&group| group != 0)
}

pub fn send_to_group(group: c_int, signal: Signal) -> usize {
    Process::alive().filter(|process| process.group() == group).map(|process| send_or_end(process, signal)).count()
}

/// POSIX: a terminal does not stop a group that nobody could let go on.
pub fn has_no_shell(group: c_int) -> bool {
    let has_shell = |member: Process| {
        let parent = Process::find(member.parent());
        parent.is_some_and(|parent| parent.group() != group && parent.session() == member.session())
    };
    !Process::alive().filter(|process| process.group() == group).any(has_shell)
}

pub fn setpgid(id: c_int, group: c_int) -> c_int {
    let Some(process) = Process::find_or_current(id) else { return -1 };
    process.join_group(if group == 0 { process.id() } else { group });
    0
}

pub fn getsid(id: c_int) -> c_int {
    Process::find_or_current(id).map_or(-1, Process::session)
}

pub fn tcsetpgrp(group: c_int) -> c_int {
    FOREGROUND.store(group, Relaxed);
    0
}

pub fn tcgetpgrp() -> c_int {
    FOREGROUND.load(Relaxed)
}

pub fn killpg(group: c_int, number: c_int) -> c_int {
    match Signal::new(number) {
        Some(signal) if group > 0 => send_to_group(group, signal) as c_int,
        _ => -1,
    }
}

pub fn getpgid(id: c_int) -> c_int {
    Process::find_or_current(id).map_or(-1, Process::group)
}

pub fn setsid() -> c_int {
    let Some(process) = Process::current() else { return -1 };
    process.start_session();
    process.id()
}
