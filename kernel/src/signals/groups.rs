use core::ffi::c_int;
use core::sync::atomic::{AtomicI32, Ordering::Relaxed};

use capi::export;

use super::Signal;
use super::send::send;
use crate::processes::Process;

/// The one that keys like Ctrl+C reach.
static FOREGROUND: AtomicI32 = AtomicI32::new(0);

export! {
    fn app_setpgid(id: c_int, group: c_int) -> c_int {
        let Some(process) = Process::find_or_current(id) else { return -1 };
        process.set(|program| program.pgid = if group == 0 { program.pid } else { group });
        0
    }
    fn app_getpgid(id: c_int) -> c_int { Process::find_or_current(id).map_or(-1, Process::group) }
    fn app_getsid(id: c_int) -> c_int { Process::find_or_current(id).map_or(-1, |process| process.get(|program| program.sid)) }
    fn app_setsid() -> c_int {
        let Some(process) = Process::current() else { return -1 };
        process.set(|program| (program.sid, program.pgid) = (program.pid, program.pid));
        process.id()
    }
    fn app_tcsetpgrp(group: c_int) -> c_int { FOREGROUND.store(group, Relaxed); 0 }
    fn app_tcgetpgrp() -> c_int { FOREGROUND.load(Relaxed) }
    fn app_killpg(group: c_int, number: c_int) -> c_int {
        if group <= 0 {
            return -1;
        }
        let members = Process::alive().filter(|process| process.group() == group);
        members.map(|process| if let Some(signal) = Signal::new(number) { send(process, signal) }).count() as c_int
    }
}
