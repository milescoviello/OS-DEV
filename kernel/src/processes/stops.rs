use core::ffi::c_int;
use core::sync::atomic::Ordering::*;

use super::wait::{self, Event, Wanted};
use super::{Process, TASKS_STAY};
use crate::signals;
use crate::task::{self, Task};

#[repr(u8)]
enum News {
    Nothing,
    Stopping,
    Stopped,
    GoesOn,
}

/// The parent hears of a stop when nothing of the program runs any more.
pub fn this_task_rests(is_going_to_sleep: bool) {
    if let Some(process) = Process::current().filter(|process| process.is_stopped()) {
        process.report_rest(is_going_to_sleep);
    }
}

impl Process {
    pub fn is_stopped(self) -> bool {
        self.0.stopped_by.load(Acquire) != 0
    }

    pub fn stop(self, signal: c_int) {
        if self.0.stopped_by.swap(signal, AcqRel) != 0 {
            return;
        }
        self.0.news.store(News::Stopping as u8, Release);
        {
            let _tasks_stay = TASKS_STAY.lock();
            // SAFETY: a task leaves the table before it is freed, and that takes the lock.
            self.tasks().for_each(|task| unsafe { task::pause(task) });
        }
        self.report_rest(false);
    }

    fn report_rest(self, is_going_to_sleep: bool) {
        let own = task::current();
        let does_rest = |other: &Task| {
            other.pause_pending == 0 || core::ptr::eq(other, own) && (other.in_kernel == 0 || is_going_to_sleep)
        };
        let is_first = || {
            let (from, to) = (News::Stopping as u8, News::Stopped as u8);
            self.0.news.compare_exchange(from, to, AcqRel, Relaxed).is_ok()
        };
        if self.with_tasks(|tasks| tasks.filter(|other| !does_rest(other)).count() == 0) && is_first() {
            self.tell_parent(News::Stopped);
        }
    }

    pub fn go_on(self) {
        if self.has_ended() || self.0.stopped_by.swap(0, AcqRel) == 0 {
            return;
        }
        {
            let _tasks_stay = TASKS_STAY.lock();
            // SAFETY: as above.
            self.tasks().filter_map(|task| unsafe { task.as_mut() }).for_each(task::resume);
        }
        self.tell_parent(News::GoesOn);
    }

    fn tell_parent(self, news: News) {
        self.0.news.store(news as u8, Release);
        wait::child_changed(self);
        if let Some(parent) = Self::find(self.parent()).filter(|parent| !signals::ignores_stops(*parent)) {
            let stopped_by = self.0.stopped_by.load(Acquire);
            let event = if stopped_by == 0 { Event::GoesOn } else { Event::Stopped(stopped_by) };
            signals::send(parent, wait::news_of(self, event));
        }
    }

    pub fn take_news(self, wanted: &Wanted) -> Option<Event> {
        let news = self.0.news.load(Acquire);
        let event = if news == News::Stopped as u8 && wanted.sees_stops {
            Event::Stopped(self.0.stopped_by.load(Acquire))
        } else if news == News::GoesOn as u8 && wanted.sees_going_on {
            Event::GoesOn
        } else {
            return None;
        };
        if !wanted.stays {
            self.0.news.store(News::Nothing as u8, Release);
        }
        Some(event)
    }
}
