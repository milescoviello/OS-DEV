use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::ffi::{c_int, c_ulong};
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicI32, AtomicU8, Ordering::Relaxed};

use super::kinds::{File, Kind};
use super::{Open, count};
use crate::bindings::{EPOLL_CTL_ADD, EPOLL_CTL_DEL, EPOLL_CTL_MOD, epoll_event, task_state_t_TASK_BLOCKED};
use crate::lock::TaskLock;
use crate::processes::Process;
use crate::task::{self, Task};

const MOST: usize = 256;
const ONCE_PER_CHANGE: u32 = 1 << 31;
const ONCE: u32 = 1 << 30;

const BAD_DESCRIPTOR: c_int = -9;
const NOT_WATCHED: c_int = -2;
const ALREADY_WATCHED: c_int = -17;
const WRONG_ARGUMENT: c_int = -22;
const NO_ROOM: c_int = -28;

struct Item {
    number: c_int,
    /// Does not keep the file open, so an item ends with the last descriptor of its file.
    open: Weak<Open>,
    events: u32,
    data: c_ulong,
    reported_at: Option<u32>,
    is_done: bool,
}

/// Asking a network socket whether it is ready can take a while, so other tasks run meanwhile.
pub struct Epoll(TaskLock<Vec<Item>>);

impl Item {
    fn is_for(&self, number: c_int, open: &Arc<Open>) -> bool {
        self.number == number && self.open.as_ptr() == Arc::as_ptr(open)
    }

    fn wants(&self, what: u32) -> bool {
        self.events & what != 0
    }
}

impl Epoll {
    pub fn new() -> Self {
        Self(TaskLock::new(Vec::new()))
    }

    pub fn change(
        &self,
        operation: c_int,
        number: c_int,
        open: Option<Arc<Open>>,
        events: u32,
        data: c_ulong,
    ) -> Result<(), c_int> {
        let Some(open) = open else {
            return Err(if operation as u32 == EPOLL_CTL_DEL { NOT_WATCHED } else { BAD_DESCRIPTOR });
        };
        let new = Item { number, open: Arc::downgrade(&open), events, data, reported_at: None, is_done: false };
        let mut items = self.0.lock();
        let place = items.iter().position(|item| item.is_for(number, &open));
        match (operation as u32, place) {
            (EPOLL_CTL_ADD, Some(_)) => return Err(ALREADY_WATCHED),
            (EPOLL_CTL_ADD, None) => {
                items.retain(|item| item.open.strong_count() > 0);
                if items.len() == MOST || items.try_reserve(1).is_err() {
                    return Err(NO_ROOM);
                }
                items.push(new);
            }
            (EPOLL_CTL_MOD, Some(place)) => items[place] = new,
            (EPOLL_CTL_DEL, Some(place)) => {
                items.swap_remove(place);
            }
            (EPOLL_CTL_MOD | EPOLL_CTL_DEL, None) => return Err(NOT_WATCHED),
            _ => return Err(WRONG_ARGUMENT),
        }
        Ok(())
    }

    pub fn take_events(&self, process: Process, out: &mut [epoll_event]) -> usize {
        let mut places = out.iter_mut();
        let mut count = 0;
        for item in self.0.lock().iter_mut().filter(|item| !item.is_done) {
            let Some(open) = item.open.upgrade() else { continue };
            let changes = open.changes.load(Relaxed);
            let events = open.ready(process, item.events & !(ONCE_PER_CHANGE | ONCE));
            if events != 0 && !(item.wants(ONCE_PER_CHANGE) && item.reported_at == Some(changes)) {
                let Some(place) = places.next() else { break };
                *place = epoll_event { events, data: item.data };
                item.is_done = item.wants(ONCE);
                count += 1;
            }
            item.reported_at = (events != 0).then_some(changes);
        }
        count
    }
}

impl File for Epoll {
    fn is_polled(&self) -> bool {
        false
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "epoll")?;
        for item in self.0.lock().iter() {
            let kind = item.open.upgrade().map_or(-1, |open| open.kind.number());
            write!(out, "\n    fd {} type {kind} wants {:x}", item.number, item.events)?;
            write!(out, "{}", if item.reported_at.is_some() { " reported" } else { "" })?;
            write!(out, "{}", if item.is_done { " done" } else { "" })?;
        }
        Ok(())
    }
}

fn naps_until_ready(task: *mut Task) -> bool {
    unsafe extern "C" {
        static g_lx_pollnap: [AtomicU8; 64];
    }
    // SAFETY: a task stays in its process until it is freed, and C defines the table with this many bytes.
    let naps = |task: &Task| unsafe { g_lx_pollnap[task.id as usize % 64].load(Relaxed) != 0 };
    // SAFETY: as above.
    unsafe { task.as_ref() }.is_some_and(|task| task.state == task_state_t_TASK_BLOCKED && naps(task))
}

pub fn wake_pollers(process: Process) {
    for task in process.threads().chain([process.main_task()]).filter(|&task| naps_until_ready(task)) {
        // SAFETY: as above.
        unsafe { task::wake(task) };
    }
}

pub fn note_other_side_ready(is_it: impl Fn(&Kind) -> bool) {
    unsafe extern "C" {
        static g_lx_nappers: AtomicI32;
    }
    // SAFETY: C defines the counter, and `AtomicI32` has the layout of its `int`.
    if unsafe { &g_lx_nappers }.load(Relaxed) <= 0 {
        return;
    }
    for process in Process::alive() {
        let note = |open: &Arc<Open>| {
            let is_it = is_it(&open.kind);
            if is_it {
                open.note_change();
            }
            is_it
        };
        if count(process, note) > 0 {
            wake_pollers(process);
        }
    }
}
