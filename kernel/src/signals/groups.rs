use core::ffi::c_int;
use core::sync::atomic::{AtomicI32, Ordering::Relaxed};

use capi::export;

use super::Signal;
use super::send::send;
use crate::processes::Process;

/// The one that keys like Ctrl+C reach.
static FOREGROUND: AtomicI32 = AtomicI32::new(0);

pub fn foreground() -> Option<c_int> {
    Some(FOREGROUND.load(Relaxed)).filter(|&group| group != 0)
}

pub fn send_to_group(group: c_int, signal: Signal) -> usize {
    Process::alive().filter(|process| process.group() == group).map(|process| send(process, signal)).count()
}

export! {
    fn app_setpgid(id: c_int, group: c_int) -> c_int {
        let Some(process) = Process::find_or_current(id) else { return -1 };
        process.join_group(if group == 0 { process.id() } else { group });
        0
    }
    fn app_getpgid(id: c_int) -> c_int { Process::find_or_current(id).map_or(-1, Process::group) }
    fn app_getsid(id: c_int) -> c_int { Process::find_or_current(id).map_or(-1, Process::session) }
    fn app_setsid() -> c_int {
        let Some(process) = Process::current() else { return -1 };
        process.start_session();
        process.id()
    }
    fn app_tcsetpgrp(group: c_int) -> c_int { FOREGROUND.store(group, Relaxed); 0 }
    fn app_tcgetpgrp() -> c_int { FOREGROUND.load(Relaxed) }
    fn app_killpg(group: c_int, number: c_int) -> c_int {
        match Signal::new(number) {
            Some(signal) if group > 0 => send_to_group(group, signal) as c_int,
            _ => -1,
        }
    }
}
