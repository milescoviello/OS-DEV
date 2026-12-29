use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::cell::Cell;
use core::ffi::{c_int, c_ulong};
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::kinds::{File, Kind};
use super::{Open, count};
use crate::linux_calls::waiting;
use crate::lock::TaskLock;
use crate::processes::Process;
use crate::signals::CHANGE;
use crate::signals::send::raise_for;
use crate::task::BLOCKED;
use crate::task::{self, Task};
use abi::{EPOLL_CTL_ADD, EPOLL_CTL_DEL, EPOLL_CTL_MOD, epoll_event};

const MOST: usize = 4096;
const ONCE_PER_CHANGE: u32 = 1 << 31;
const ONCE: u32 = 1 << 30;

const BAD_DESCRIPTOR: c_int = -9;
const NOT_WATCHED: c_int = -2;
const ALREADY_WATCHED: c_int = -17;
const WRONG_ARGUMENT: c_int = -22;
const NO_ROOM: c_int = -28;

pub static ANY_SIGNALS: AtomicBool = AtomicBool::new(false);

struct Item {
    number: c_int,
    /// Does not keep the file open, so an item ends with the last descriptor of its file.
    open: Weak<Open>,
    events: u32,
    data: c_ulong,
    reported_at: Option<u32>,
    reported: u32,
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
        let new =
            Item { number, open: Arc::downgrade(&open), events, data, reported_at: None, reported: 0, is_done: false };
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
            let is_known = item.reported_at == Some(changes) && events & !item.reported == 0;
            if events != 0 && !(item.wants(ONCE_PER_CHANGE) && is_known) {
                let Some(place) = places.next() else { break };
                *place = epoll_event { events, data: item.data };
                item.is_done = item.wants(ONCE);
                count += 1;
            }
            (item.reported_at, item.reported) = ((events != 0).then_some(changes), events);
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
    // SAFETY: a task stays in its process until it is freed.
    unsafe { task.as_ref() }.is_some_and(|task| task.state == BLOCKED && waiting::naps(task.id))
}

pub fn wake_pollers(process: Process) {
    for task in process.threads().chain([process.main_task()]).filter(|&task| naps_until_ready(task)) {
        // SAFETY: as above.
        unsafe { task::wake(task) };
    }
}

pub fn note_other_side_ready(is_it: impl Fn(&Kind) -> bool) {
    if !waiting::is_anyone_napping() && !ANY_SIGNALS.load(Relaxed) {
        return;
    }
    let owner = Cell::new(None);
    for process in Process::alive() {
        let note = |open: &Arc<Open>| {
            let is_it = is_it(&open.kind);
            if is_it {
                open.note_change();
                owner.set(open.owner_to_signal().or(owner.get()));
            }
            is_it
        };
        if count(process, note) > 0 {
            wake_pollers(process);
        }
    }
    if let Some(owner) = owner.get() {
        raise_for(owner, CHANGE);
    }
}
