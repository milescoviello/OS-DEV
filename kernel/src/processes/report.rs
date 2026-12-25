use alloc::vec::Vec;
use core::ffi::{CStr, c_int};
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering::Relaxed};

use capi::export;

use super::activity::CALLS;
use super::{MOST, Process, activity, names};
use crate::bindings::{app_futex_dump, lx_syscall_name, lx_trace_dump_last, lx_trace_dump_pid};
use crate::descriptors::{
    self,
    transfer::{NETWORK_CALLS, g_net_trace},
};
use crate::memory::{frames, tables, window};
use crate::task::Task;
use crate::{log, mappings, task, timer};

const STATES: [&str; 5] = ["READY", "RUNNING", "BLOCKED", "DEAD", "STOPPED"];
const READY: usize = 0;
const BLOCKED: usize = 2;
const DEAD: usize = 3;
const STOPPED: usize = 4;

#[unsafe(no_mangle)]
static g_lx_syshist: AtomicI32 = AtomicI32::new(0);

struct Quiet {
    calls: AtomicU64,
    checks: AtomicU32,
    is_reported: AtomicBool,
}

static QUIET: [Quiet; MOST] =
    [const { Quiet { calls: AtomicU64::new(0), checks: AtomicU32::new(0), is_reported: AtomicBool::new(false) } };
        MOST];

fn is_due(next: &AtomicU64, every_ms: u64) -> bool {
    let now = timer::ms();
    let is_due = now >= next.load(Relaxed);
    if is_due {
        next.store(now + every_ms, Relaxed);
    }
    is_due
}

fn state(task: &Task) -> usize {
    (task.state as usize).min(STATES.len() - 1)
}

fn name(task: &Task) -> &CStr {
    // SAFETY: a task's name always ends with a zero.
    unsafe { CStr::from_ptr(task.name.as_ptr()) }
}

/// The word at an address of a program that may not run now.
fn word(root: u64, address: u64) -> Option<u64> {
    let physical = tables::translate(root, address)?;
    // SAFETY: the page is mapped in the window, and the caller passes a multiple of 8.
    Some(unsafe { window::<u64>(physical).read_volatile() })
}

/// Where the thread is, and which addresses on its stack look like callers.
fn log_place(process: Process, instruction: u64, stack: u64) {
    const WORDS: u64 = 256;
    const MOST_CALLERS: usize = 4;
    match mappings::place_of(process, instruction) {
        Some((path, offset)) => log!("[app]        at {} + {offset:x}", path.bytes().escape_ascii()),
        None => log!("[app]        at {instruction:x} (no file)"),
    }
    let is_general = |path: &[u8]| {
        let name = path.rsplit(|&byte| byte == b'/').next().unwrap_or(path);
        name.starts_with(b"libc.") || name.starts_with(b"libpt")
    };
    let words = (stack & !7..).step_by(8).take(WORDS as usize).map_while(|address| word(process.root(), address));
    let callers =
        words.filter_map(|word| mappings::place_of(process, word)).filter(|(path, _)| !is_general(path.bytes()));
    for (path, offset) in callers.take(MOST_CALLERS) {
        log!("[app]        <- {} + {offset:x}", path.bytes().escape_ascii());
    }
}

/// The places are printed after the tasks, because looking them up can wait for the process.
pub fn log_threads(process: Process) {
    let mut places = Vec::new();
    process.with_tasks(|tasks| {
        for task in tasks {
            log!(
                "[app] pid {} thread {} '{}' {} wchan={:x} wake_pending={}",
                process.id(),
                task.id,
                name(task).to_bytes().escape_ascii(),
                STATES[state(task)],
                task.wchan,
                task.wake_pending
            );
            // SAFETY: the frame is on the kernel stack of the task, which stays.
            if let Some(registers) = unsafe { task.uframe.as_ref() } {
                places.push((task.id, registers.rip, registers.rsp));
            }
        }
    });
    for (id, instruction, stack) in places {
        log!("[app]   thread {id}:");
        log_place(process, instruction, stack);
    }
}

fn log_waiting(process: Process) {
    let mut counts = [0; STATES.len()];
    let mut places: Vec<(u64, u32)> = Vec::new();
    process.with_tasks(|tasks| {
        for task in tasks.filter(|task| state(task) != DEAD) {
            counts[state(task)] += 1;
            if state(task) == BLOCKED {
                match places.iter_mut().find(|(place, _)| *place == task.wchan) {
                    Some((_, count)) => *count += 1,
                    None => places.push((task.wchan, 1)),
                }
            }
        }
    });
    let total: u32 = counts.iter().sum();
    let (id, ended) = (process.id(), if process.has_ended() { " (EXITED)" } else { "" });
    log!("[wait] pid {id}{ended}: {total} threads, by state {STATES:?} = {counts:?}");
    if total > 0 && counts[STOPPED] == total {
        log!("[wait]   every thread was stopped, so the process has ended and does not hang");
    }
    for (place, count) in places {
        log!("[wait]   {count} thread(s) BLOCKED at {place:#x}");
    }
}

fn log_calls(process: Process) {
    const SHOWN: usize = 8;
    const FEW: u32 = 400;
    let counts = &activity(process).since_last_look;
    let mut taken = Vec::new();
    if taken.try_reserve_exact(CALLS).is_err() {
        return;
    }
    taken.extend(counts.iter().map(|count| count.swap(0, Relaxed)).enumerate().filter(|(_, count)| *count > 0));
    taken.sort_unstable_by_key(|(_, count)| core::cmp::Reverse(*count));
    let total: u32 = taken.iter().map(|(_, count)| count).sum();
    log!("[syshist] pid {}: {total} call(s) since the last sample, {}K free", process.id(), frames::bytes_free() >> 10);
    for (number, count) in taken.iter().take(SHOWN) {
        // SAFETY: returns a constant text.
        let name = unsafe { CStr::from_ptr(lx_syscall_name(*number as u64)) };
        log!("[syshist]   {count:6} x syscall {number} ({})", name.to_bytes().escape_ascii());
    }
    if (1..FEW).contains(&total) {
        // SAFETY: prints a table of plain numbers.
        unsafe { lx_trace_dump_pid(c"this sample".as_ptr(), 24, process.id()) };
    }
}

fn running_linux_programs() -> impl Iterator<Item = Process> {
    Process::alive().filter(|&process| activity(process).calls.load(Relaxed) > 0)
}

fn watch_for_silence(process: Process) {
    const FEW: u64 = 8;
    const CHECKS: u32 = 3;
    let quiet = &QUIET[process.slot()];
    let calls = activity(process).calls.load(Relaxed);
    let before = quiet.calls.swap(calls, Relaxed);
    if calls < before || calls - before >= FEW {
        quiet.checks.store(0, Relaxed);
        quiet.is_reported.store(false, Relaxed);
        return;
    }
    if quiet.checks.fetch_add(1, Relaxed) + 1 < CHECKS || quiet.is_reported.swap(true, Relaxed) {
        return;
    }
    let title = names(process).title.get();
    log!("[stall] pid {} '{}' made no system call in 45 s ({calls} total)", process.id(), title.escape_ascii());
    log_threads(process);
    process.with_tasks(|tasks| {
        for task in tasks.filter(|task| state(task) == READY) {
            // SAFETY: the task stays.
            unsafe { task::report(core::ptr::from_ref(task).cast_mut()) };
        }
    });
    // SAFETY: these print tables of plain numbers.
    unsafe {
        app_futex_dump();
        lx_trace_dump_pid(c"the stall".as_ptr(), 40, process.id());
    }
}

export! {
    fn app_stall_watchdog() {
        const EVERY_MS: u64 = 15_000;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        if is_due(&NEXT, EVERY_MS) {
            for process in running_linux_programs() {
                if g_lx_syshist.load(Relaxed) != 0 {
                    log_calls(process);
                }
                watch_for_silence(process);
            }
        }
    }
    fn app_net_stall_watch() {
        const EVERY_MS: u64 = 5000;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        static CALLS_BEFORE: AtomicU64 = AtomicU64::new(0);
        static IS_REPORTED: AtomicBool = AtomicBool::new(false);
        if g_net_trace.load(Relaxed) == 0 || !is_due(&NEXT, EVERY_MS) {
            return;
        }
        let calls = NETWORK_CALLS.load(Relaxed);
        if CALLS_BEFORE.swap(calls, Relaxed) != calls {
            return IS_REPORTED.store(false, Relaxed);
        }
        let mut waiting = running_linux_programs().filter(|&process| descriptors::count_streams(process) > 0);
        let Some(process) = waiting.next().filter(|_| !IS_REPORTED.swap(true, Relaxed)) else { return };
        log!("[nettrace] pid {} has not touched a socket in 5 s. It does this instead:", process.id());
        // SAFETY: prints a table of plain numbers.
        unsafe { lx_trace_dump_last(c"the quiet socket".as_ptr(), 0) };
        descriptors::report(process, "no network traffic for 5 s");
        log_threads(process);
    }
    fn app_dump_threads(id: c_int) {
        if let Some(process) = Process::find(id) { log_threads(process); }
    }
    fn app_wait_summary(id: c_int) {
        match Process::find(id) {
            Some(process) => log_waiting(process),
            None => log!("[wait] pid {id} is gone"),
        }
    }
    fn app_state_of(id: c_int) -> c_int {
        const ENDED: c_int = -1;
        const WITHOUT_TASK: c_int = -2;
        let process = Process::find(id).filter(|process| !process.has_ended());
        let of_main = |process: Process| process.with_tasks(|tasks| tasks.next().map(|task| task.state as c_int));
        process.map_or(ENDED, |process| of_main(process).unwrap_or(WITHOUT_TASK))
    }
    fn app_thread_count(id: c_int) -> c_int {
        let count = |process: Process| process.with_tasks(|tasks| tasks.filter(|task| state(task) != DEAD).count());
        Process::find(id).map_or(-1, |process| count(process) as c_int)
    }
    fn app_biggest_pid() -> c_int {
        let count = |process: &Process| process.with_tasks(|tasks| tasks.filter(|task| state(task) != DEAD).count());
        Process::alive().filter(|process| count(process) > 1).max_by_key(count).map_or(-1, Process::id)
    }
}

export! {
    unsafe fn app_live_pids(out: *mut c_int, most: c_int) -> c_int {
        let found = running_linux_programs().take(usize::try_from(most).unwrap_or(0));
        found.enumerate().map(|(index, process)| out.add(index).write(process.id())).count() as c_int
    }
}
