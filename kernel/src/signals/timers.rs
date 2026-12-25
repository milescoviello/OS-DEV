use core::ffi::{c_int, c_long};
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use capi::export;

use super::send::{send, send_with_value};
use super::{Sent, Signal, with};
use crate::processes::Process;
use crate::processes::limits::{self, Limit};
use crate::{task, timer};

const MOST: usize = 8;
const ALARM: Signal = Signal(14);
const OUT_OF_TIME: Signal = Signal(24);
const FROM_TIMER: i32 = -2;
const MS_PER_SECOND: u64 = 1000;

#[derive(Clone, Copy)]
struct Timer {
    signal: Signal,
    value: u64,
    next_ms: Option<u64>,
    interval_ms: u64,
}

#[derive(Clone, Copy)]
pub struct Timers {
    all: [Option<Timer>; MOST],
    alarm_at: Option<u64>,
    alarm_interval: u64,
}

/// One bit for each process that has a timer, so that a tick looks at no other.
static HAVE_TIMERS: AtomicU32 = AtomicU32::new(0);

impl Timers {
    pub const NONE: Self = Self { all: [None; MOST], alarm_at: None, alarm_interval: 0 };

    fn take_due(&mut self, now_ms: u64) -> impl Iterator<Item = Sent> {
        self.all.iter_mut().flatten().filter_map(move |timer| {
            let due = timer.next_ms.filter(|&due| now_ms >= due)?;
            timer.next_ms = (timer.interval_ms > 0).then(|| due + timer.interval_ms);
            Some(Sent { signal: timer.signal, code: FROM_TIMER, value: timer.value })
        })
    }
}

fn on_timer<T>(id: c_int, run: impl FnOnce(&mut Option<Timer>) -> T) -> Option<T> {
    with(Process::current()?, |signals| {
        let timer = signals.timers.all.get_mut(usize::try_from(id).ok()?)?;
        timer.is_some().then(|| run(timer))
    })
}

fn set_alarm(delay: u64, interval: u64) {
    if let Some(process) = Process::current() {
        with(process, |signals| {
            signals.timers.alarm_at = (delay > 0).then(|| timer::ticks() + delay);
            signals.timers.alarm_interval = if delay > 0 { interval } else { 0 };
        });
    }
}

export! {
    fn app_timer_create(number: c_int, value: u64) -> c_long {
        let (Some(process), Some(signal)) = (Process::current(), Signal::new(number)) else { return -1 };
        let id = with(process, |signals| {
            let id = signals.timers.all.iter().position(Option::is_none)?;
            signals.timers.all[id] = Some(Timer { signal, value, next_ms: None, interval_ms: 0 });
            Some(id)
        });
        HAVE_TIMERS.fetch_or(1 << process.slot(), Relaxed);
        id.map_or(-1, |id| id as c_long)
    }
    fn app_timer_settime(id: c_int, is_absolute: c_int, value_ms: u64, interval_ms: u64) -> c_long {
        let start = if is_absolute == 0 { timer::ms() } else { 0 };
        let is_set = on_timer(id, |timer| {
            if let Some(timer) = timer {
                timer.next_ms = (value_ms > 0).then(|| start.saturating_add(value_ms));
                timer.interval_ms = if value_ms > 0 { interval_ms } else { 0 };
            }
        });
        if is_set.is_some() { 0 } else { -1 }
    }
    fn app_timer_gettime(id: c_int) -> c_long {
        let next = on_timer(id, |timer| timer.and_then(|timer| timer.next_ms));
        next.map_or(-1, |next| next.unwrap_or(0).saturating_sub(timer::ms()) as c_long)
    }
    fn app_timer_delete(id: c_int) -> c_long { if on_timer(id, |timer| *timer = None).is_some() { 0 } else { -1 } }
    fn app_timer_tick() {
        let have = HAVE_TIMERS.load(Relaxed);
        if have == 0 {
            return;
        }
        for process in Process::all().filter(|process| have >> process.slot() & 1 != 0) {
            let now = timer::ms();
            let mut due = [None; MOST];
            with(process, |signals| due.iter_mut().zip(signals.timers.take_due(now)).for_each(|(to, sent)| *to = Some(sent)));
            for sent in due.into_iter().flatten() {
                send_with_value(process, sent);
            }
        }
    }
    fn app_set_alarm(ticks: u64) { set_alarm(ticks, ticks) }
    fn app_setitimer(delay: u64, interval: u64) { set_alarm(delay, interval) }
    fn app_alarm_tick() {
        let Some(process) = Process::current() else { return };
        let now = timer::ticks();
        let is_due = with(process, |signals| {
            let timers = &mut signals.timers;
            let due = timers.alarm_at.filter(|&at| now >= at)?;
            timers.alarm_at = (timers.alarm_interval > 0).then(|| due + timers.alarm_interval);
            Some(())
        });
        if is_due.is_some() {
            send(process, ALARM);
        }
    }
    fn app_cpulimit_tick() {
        const REMIND_AFTER_TICKS: u64 = 100;
        let Some(process) = Process::current() else { return };
        let limit = limits::get(process, Limit::ProcessorTime);
        let next = process.get(|program| program.cpulimit_next);
        // SAFETY: the running task stays while it runs.
        let used_ms = unsafe { task::current().as_ref() }.map_or(0, |task| task.utime_ms + task.stime_ms);
        if used_ms >= limit.saturating_mul(MS_PER_SECOND) && timer::ticks() >= next {
            process.set(|program| program.cpulimit_next = timer::ticks() + REMIND_AFTER_TICKS);
            send(process, OUT_OF_TIME);
        }
    }
}

export! {
    unsafe fn app_getitimer(remaining: *mut u64, interval: *mut u64) {
        let timers = Process::current().map(|process| with(process, |signals| signals.timers));
        let (at, every) = timers.map_or((None, 0), |timers| (timers.alarm_at, timers.alarm_interval));
        if let Some(remaining) = remaining.as_mut() {
            *remaining = at.map_or(0, |at| at.saturating_sub(timer::ticks()));
        }
        if let Some(interval) = interval.as_mut() {
            *interval = every;
        }
    }
}
