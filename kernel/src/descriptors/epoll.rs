use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::cell::Cell;
use core::ffi::{c_int, c_ulong};
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

use super::kinds::{File, Kind};
use super::polling::Again;
use super::{Open, count};
use crate::lock::{Lock, TaskLock};
use crate::processes::Process;
use crate::signals::CHANGE;
use crate::signals::send::raise_for;
use crate::task::Task;
use crate::wait::Waiters;
use abi::{EPOLL_CTL_ADD, EPOLL_CTL_DEL, EPOLL_CTL_MOD, epoll_event};

const MOST: usize = 4096;
const ONCE_PER_CHANGE: u32 = 1 << 31;
const ONCE: u32 = 1 << 30;

const BAD_DESCRIPTOR: c_int = -9;
const NOT_WATCHED: c_int = -2;
const ALREADY_WATCHED: c_int = -17;
const WRONG_ARGUMENT: c_int = -22;
const NO_ROOM: c_int = -28;
const NOT_POSSIBLE: c_int = -1;
const TOO_DEEP: c_int = -40;
const MOST_LEVELS: usize = 5;

pub static ANY_SIGNALS: AtomicBool = AtomicBool::new(false);

/// Those that wait for any set of files, because what is added to one has to be waited for too.
static WAITING: Lock<Waiters> = Lock::new(Waiters::new());

pub fn forget(task: *mut Task) {
    WAITING.lock().forget(task);
}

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

pub struct Epoll {
    /// Asking a network socket whether it is ready can take a while, so other tasks run meanwhile.
    items: TaskLock<Vec<Item>>,
    /// Stays when the sets above are gone, so that it is never too small.
    sets_above: AtomicUsize,
}

/// Two tasks that each put a set into the other one's would make a circle that neither of them sees.
static NESTING: TaskLock<()> = TaskLock::new(());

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
        Self { items: TaskLock::new(Vec::new()), sets_above: AtomicUsize::new(0) }
    }

    pub fn change(
        &self,
        operation: c_int,
        number: c_int,
        open: Option<Arc<Open>>,
        events: u32,
        data: c_ulong,
    ) -> Result<(), c_int> {
        let open = open.ok_or(BAD_DESCRIPTOR)?;
        let inner = match &open.kind {
            Kind::File(_) | Kind::Memory(_) => return Err(NOT_POSSIBLE),
            Kind::Epoll(inner) if operation as u32 == EPOLL_CTL_ADD => Some(inner),
            _ => None,
        };
        let _one_at_a_time = inner.map(|_| NESTING.lock());
        let sets_above = self.sets_above.load(Relaxed) + 1;
        if inner.is_some_and(|inner| inner.levels_without(self).is_none_or(|levels| sets_above + levels > MOST_LEVELS))
        {
            return Err(TOO_DEEP);
        }
        let new =
            Item { number, open: Arc::downgrade(&open), events, data, reported_at: None, reported: 0, is_done: false };
        let mut items = self.items.lock();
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
        drop(items);
        if let Some(inner) = inner {
            inner.move_down(sets_above);
        }
        WAITING.lock().wake();
        Ok(())
    }

    fn levels_without(&self, outer: &Self) -> Option<usize> {
        if core::ptr::eq(self, outer) {
            return None;
        }
        let items = self.items.lock();
        let deepest = items.iter().filter_map(|item| item.open.upgrade()).try_fold(0, |deepest, open| {
            let levels = if let Kind::Epoll(inner) = &open.kind { inner.levels_without(outer)? } else { 0 };
            Some(levels.max(deepest))
        })?;
        Some(deepest + 1)
    }

    fn move_down(&self, sets_above: usize) {
        if self.sets_above.fetch_max(sets_above, Relaxed) >= sets_above {
            return;
        }
        for open in self.items.lock().iter().filter_map(|item| item.open.upgrade()) {
            if let Kind::Epoll(inner) = &open.kind {
                inner.move_down(sets_above + 1);
            }
        }
    }

    pub fn take_events(&self, process: Process, out: &mut [epoll_event]) -> usize {
        let mut places = out.iter_mut();
        let mut count = 0;
        let mut items = self.items.lock();
        let mut first_left_out = 0;
        for (index, item) in items.iter_mut().enumerate().filter(|(_, item)| !item.is_done) {
            let Some(open) = item.open.upgrade() else { continue };
            let changes = open.changes.load(Relaxed).wrapping_add(open.kind.file().times_changed());
            let events = open.ready(process, item.events & !(ONCE_PER_CHANGE | ONCE));
            let is_known = item.reported_at == Some(changes) && events & !item.reported == 0;
            if events != 0 && !(item.wants(ONCE_PER_CHANGE) && is_known) {
                let Some(place) = places.next() else {
                    first_left_out = index;
                    break;
                };
                *place = epoll_event { events, data: item.data };
                item.is_done = item.wants(ONCE);
                count += 1;
            }
            (item.reported_at, item.reported) = ((events != 0).then_some(changes), events);
        }
        // Who asks for a few events at a time would never hear of the others.
        items.rotate_left(first_left_out);
        count
    }
}

impl File for Epoll {
    fn can_read(&self, process: Process) -> bool {
        self.items.lock().iter().filter(|item| !item.is_done).any(|item| {
            item.open.upgrade().is_some_and(|open| open.ready(process, item.events & !(ONCE_PER_CHANGE | ONCE)) != 0)
        })
    }

    fn hear(&self, _: u32, joins: bool) -> Again {
        WAITING.lock().hear(joins);
        let items = self.items.lock();
        let open =
            items.iter().filter(|item| !item.is_done || !joins).filter_map(|item| Some((item, item.open.upgrade()?)));
        let again = open.map(|(item, open)| open.kind.file().hear(item.events, joins)).min();
        again.unwrap_or(Again::WhenWoken)
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "epoll")?;
        for item in self.items.lock().iter() {
            let kind = item.open.upgrade().map_or(-1, |open| open.kind.number());
            write!(out, "\n    fd {} type {kind} wants {:x}", item.number, item.events)?;
            write!(out, "{}", if item.reported_at.is_some() { " reported" } else { "" })?;
            write!(out, "{}", if item.is_done { " done" } else { "" })?;
        }
        Ok(())
    }
}

/// For programs that asked for a signal when a file changes. Who waits for the file hears of it from the file.
pub fn signal_change(is_it: impl Fn(&Kind) -> bool) {
    if !ANY_SIGNALS.load(Relaxed) {
        return;
    }
    let owner = Cell::new(None);
    for process in Process::alive() {
        count(process, |open: &Arc<Open>| {
            let is_it = is_it(&open.kind);
            if is_it {
                owner.set(open.owner_to_signal().or(owner.get()));
            }
            is_it
        });
    }
    if let Some(owner) = owner.get() {
        raise_for(owner, CHANGE);
    }
}
