use core::ffi::{c_int, c_long};
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::send::{send_or_end, send_to_own_thread, send_to_thread_with_value, send_with_value};
use super::{MOST_PROCESSES, Queue, Sent, Signal, Signals, with};
use crate::processes::Process;
use crate::processes::limits::{self, Limit};
use crate::{task, timer};

const MOST: usize = 16;
const ALARM: Signal = Signal(14);
const OUT_OF_TIME: Signal = Signal(24);
const PROGRAM_USED_TIME: Signal = Signal(26);
const USED_TIME: Signal = Signal(27);
pub const FROM_TIMER: i32 = -2;
const MS_PER_SECOND: u64 = 1000;
const NS_PER_MS: u64 = 1_000_000;

#[derive(Clone, Copy)]
pub enum Tells {
    Nobody,
    Process(Signal),
    Thread(Signal, c_int),
}

#[derive(Clone, Copy)]
struct Timer {
    tells: Tells,
    value: u64,
    next_ns: Option<u64>,
    interval_ns: u64,
    missed: u32,
    measure: Measure,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Measure {
    RealTime,
    Time,
    UsedByProcess,
    UsedByThread(c_int),
}

impl Measure {
    /// Looks at the tasks of the process, so the caller must not hold its signals.
    pub fn now_ns(self, process: Process) -> u64 {
        let used_by = |id| {
            process.with_tasks(|mut tasks| Iterator::find(&mut tasks, |task| task.id == id).map(task::cycles_used_by))
        };
        match self {
            Self::RealTime | Self::Time => timer::ns(),
            Self::UsedByProcess => timer::ns_of_cycles(process.used().cycles),
            Self::UsedByThread(id) => used_by(id).map_or(0, timer::ns_of_cycles),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Clock {
    Real,
    /// Only while the program itself runs, not the kernel for it.
    OfProgram,
    OfProcess,
}

/// These go on only while a thread of the process has a CPU.
#[derive(Clone, Copy, Default)]
struct Countdown {
    left: u64,
    interval: u64,
}

#[derive(Clone, Copy)]
pub struct Timers {
    all: [Option<Timer>; MOST],
    of_program: Countdown,
    of_process: Countdown,
    alarm_at: Option<u64>,
    alarm_interval: u64,
    next_reminder: u64,
}

struct Owners([AtomicU64; MOST_PROCESSES.div_ceil(BITS)]);

const BITS: usize = u64::BITS as usize;

static HAVE_TIMERS: Owners = Owners::new();
static HAVE_ALARMS: Owners = Owners::new();
static HAVE_COUNTDOWNS: Owners = Owners::new();

impl Owners {
    const fn new() -> Self {
        Self([const { AtomicU64::new(0) }; MOST_PROCESSES.div_ceil(BITS)])
    }

    fn place(&self, process: Process) -> (&AtomicU64, u64) {
        (&self.0[process.slot() / BITS], 1 << (process.slot() % BITS))
    }

    fn has(&self, process: Process) -> bool {
        let (word, bit) = self.place(process);
        word.load(Relaxed) & bit != 0
    }

    fn add(&self, process: Process) {
        let (word, bit) = self.place(process);
        word.fetch_or(bit, Relaxed);
    }

    fn remove(&self, process: Process) {
        let (word, bit) = self.place(process);
        word.fetch_and(!bit, Relaxed);
    }

    fn all(&self) -> impl Iterator<Item = Process> {
        let has_any = self.0.iter().any(|word| word.load(Relaxed) != 0);
        has_any.then(Process::all).into_iter().flatten().filter(|&process| self.has(process))
    }
}

impl Timer {
    fn new(tells: Tells, value: u64, measure: Measure) -> Self {
        Self { tells, value, next_ns: None, interval_ns: 0, missed: 0, measure }
    }

    fn take_times_due(&mut self, now_ns: u64) -> Option<u32> {
        let due = self.next_ns.filter(|&due| now_ns >= due)?;
        let times = (now_ns - due).checked_div(self.interval_ns).map_or(1, |more| more + 1);
        self.next_ns = (self.interval_ns > 0).then(|| due + times * self.interval_ns);
        Some(u32::try_from(times).unwrap_or(u32::MAX))
    }
}

impl Timers {
    pub const NONE: Self = Self {
        all: [None; MOST],
        of_program: Countdown { left: 0, interval: 0 },
        of_process: Countdown { left: 0, interval: 0 },
        alarm_at: None,
        alarm_interval: 0,
        next_reminder: 0,
    };

    /// The timers that a program made for itself end with it, and the alarm does not.
    pub fn go_on_to_next_program(&mut self) {
        self.all = [None; MOST];
    }
}

impl Countdown {
    fn of_ticks(first: u64, interval: u64) -> Self {
        let interval = if first > 0 { interval } else { 0 };
        Self { left: timer::cycles_of_ticks(first), interval: timer::cycles_of_ticks(interval) }
    }

    fn pass(&mut self, cycles: u64) -> bool {
        let is_due = self.left > 0 && self.left <= cycles;
        let late = cycles.saturating_sub(self.left).checked_rem(self.interval);
        self.left = if is_due { late.map_or(0, |late| self.interval - late) } else { self.left.saturating_sub(cycles) };
        is_due
    }
}

impl Queue {
    fn has_of_timer(&self, signal: Signal, id: usize) -> bool {
        let is_it = |sent: &Sent| sent.signal == signal && sent.code == FROM_TIMER && sent.who == id as u64;
        self.sent[..self.len].iter().any(is_it)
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
        HAVE_ALARMS.add(process);
    }
}

pub fn set_interval_timer(clock: Clock, first: u64, interval: u64) {
    let countdown = Countdown::of_ticks(first, interval);
    let Some(process) = Process::current().filter(|_| clock != Clock::Real) else { return set_alarm(first, interval) };
    let is_any_left = with(process, |signals| {
        let timers = &mut signals.timers;
        *(if clock == Clock::OfProgram { &mut timers.of_program } else { &mut timers.of_process }) = countdown;
        timers.of_program.left + timers.of_process.left > 0
    });
    if is_any_left { HAVE_COUNTDOWNS.add(process) } else { HAVE_COUNTDOWNS.remove(process) }
}

pub fn ticks_and_interval(clock: Clock) -> [u64; 2] {
    let timers =
        Process::current().filter(|_| clock != Clock::Real).map(|process| with(process, |signals| signals.timers));
    let Some(timers) = timers else { return ticks_and_interval_of_alarm() };
    let Countdown { left, interval } = if clock == Clock::OfProgram { timers.of_program } else { timers.of_process };
    [left, interval].map(|cycles| cycles.div_ceil(timer::cycles_of_ticks(1)))
}

pub fn tick_countdowns() {
    let [in_program, in_all] = task::cycles_since_last_tick();
    let Some(process) = Process::current().filter(|&process| HAVE_COUNTDOWNS.has(process)) else { return };
    let (of_program, of_process) = with(process, |signals| {
        let timers = &mut signals.timers;
        if timers.of_program.left + timers.of_process.left == 0 {
            HAVE_COUNTDOWNS.remove(process);
        }
        (timers.of_program.pass(in_program), timers.of_process.pass(in_all))
    });
    for (_, signal) in
        [(of_program, PROGRAM_USED_TIME), (of_process, USED_TIME)].into_iter().filter(|(is_due, _)| *is_due)
    {
        // A profiler wants to know where the thread is that used the time, and not any other one.
        if with(process, |signals| signals.is_wanted(signal)) {
            send_to_own_thread(signal);
        } else {
            send_or_end(process, signal);
        }
    }
}

pub fn ticks_and_interval_of_alarm() -> [u64; 2] {
    let timers = Process::current().map(|process| with(process, |signals| signals.timers));
    timers.map_or([0; 2], |timers| {
        [timers.alarm_at.map_or(0, |at| at.saturating_sub(timer::ticks())), timers.alarm_interval]
    })
}

fn take_due(signals: &mut Signals, now_ns: u64, id: usize) -> Option<(Tells, Sent)> {
    let timer = signals.timers.all[id].as_mut()?;
    let times = timer.take_times_due(now_ns)?;
    let (Tells::Process(signal) | Tells::Thread(signal, _)) = timer.tells else { return None };
    if signals.queue.has_of_timer(signal, id) {
        timer.missed = timer.missed.saturating_add(times);
        return None;
    }
    timer.missed = times - 1;
    Some((timer.tells, Sent { signal, code: FROM_TIMER, value: timer.value, who: id as u64, for_thread: None }))
}

pub fn tick() {
    for process in HAVE_TIMERS.all() {
        for id in 0..MOST {
            let measure =
                with(process, |signals| Some(signals.timers.all[id].filter(|timer| timer.next_ns.is_some())?.measure));
            let Some(now) = measure.map(|measure| measure.now_ns(process)) else { continue };
            match with(process, |signals| take_due(signals, now, id)) {
                Some((Tells::Thread(_, thread), sent)) => _ = send_to_thread_with_value(process, thread, sent),
                Some((_, sent)) => _ = send_with_value(process, sent),
                None => {}
            }
        }
    }
}

pub fn tick_alarm() {
    let now = timer::ticks();
    for process in HAVE_ALARMS.all() {
        let is_due = with(process, |signals| {
            let timers = &mut signals.timers;
            if timers.alarm_at.is_none() {
                HAVE_ALARMS.remove(process);
            }
            let due = timers.alarm_at.filter(|&at| now >= at)?;
            timers.alarm_at = (timers.alarm_interval > 0).then(|| due + timers.alarm_interval);
            Some(())
        });
        if is_due.is_some() {
            send_or_end(process, ALARM);
        }
    }
}

pub fn tick_limit() {
    const REMIND_AFTER_TICKS: u64 = 100;
    let Some(process) = Process::current() else { return };
    let limit = limits::get(process, Limit::ProcessorTime);
    let next = with(process, |signals| signals.timers.next_reminder);
    // SAFETY: the running task stays while it runs.
    let used_ms = unsafe { task::current().as_ref() }.map_or(0, |task| task.utime_ms + task.stime_ms);
    if used_ms >= limit.saturating_mul(MS_PER_SECOND) && timer::ticks() >= next {
        with(process, |signals| signals.timers.next_reminder = timer::ticks() + REMIND_AFTER_TICKS);
        send_or_end(process, OUT_OF_TIME);
    }
}

pub fn add(process: Process, tells: Tells, value: Option<u64>, measure: Measure) -> Option<c_int> {
    let id = with(process, |signals| {
        let id = signals.timers.all.iter().position(Option::is_none)?;
        signals.timers.all[id] = Some(Timer::new(tells, value.unwrap_or(id as u64), measure));
        Some(id)
    })?;
    HAVE_TIMERS.add(process);
    Some(id as c_int)
}

pub fn timer_create(number: c_int, value: u64) -> c_long {
    let (Some(process), Some(signal)) = (Process::current(), Signal::new(number)) else { return -1 };
    add(process, Tells::Process(signal), Some(value), Measure::Time).map_or(-1, c_long::from)
}

pub fn left_and_interval_ns(id: c_int) -> Option<[u64; 2]> {
    let timer = on_timer(id, |timer| *timer)??;
    let now = timer.measure.now_ns(Process::current()?);
    Some([timer.next_ns.map_or(0, |next| next.saturating_sub(now).max(1)), timer.interval_ns])
}

pub fn measure_of(id: c_int) -> Option<Measure> {
    on_timer(id, |timer| timer.map(|timer| timer.measure))?
}

pub fn missed(id: c_int) -> Option<u32> {
    on_timer(id, |timer| timer.map(|timer| timer.missed))?
}

pub fn set(id: c_int, next_ns: Option<u64>, interval_ns: u64) -> Option<()> {
    on_timer(id, |timer| {
        if let Some(timer) = timer {
            (timer.next_ns, timer.interval_ns) = (next_ns, next_ns.map_or(0, |_| interval_ns));
        }
    })
}

pub fn timer_settime(id: c_int, is_absolute: c_int, value_ms: u64, interval_ms: u64) -> c_long {
    let start = if is_absolute == 0 { timer::ns() } else { 0 };
    let next = (value_ms > 0).then(|| start.saturating_add(value_ms.saturating_mul(NS_PER_MS)));
    if set(id, next, interval_ms.saturating_mul(NS_PER_MS)).is_some() { 0 } else { -1 }
}

pub fn timer_gettime(id: c_int) -> c_long {
    left_and_interval_ns(id).map_or(-1, |[left, _]| left.div_ceil(NS_PER_MS) as c_long)
}

pub fn timer_delete(id: c_int) -> c_long {
    if on_timer(id, |timer| *timer = None).is_some() { 0 } else { -1 }
}

pub fn set_own_alarm(ticks: u64) {
    set_alarm(ticks, ticks)
}

pub fn setitimer(delay: u64, interval: u64) {
    set_alarm(delay, interval)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::processes::tests::{end, start};

    #[test]
    fn a_process_without_a_timer_takes_nobody_elses() {
        let processes: Vec<_> = (0..40).map(|number| start(3000 + number)).collect();
        let owners = Owners::new();
        processes.iter().for_each(|process| owners.add(*process));
        owners.remove(processes[0]);
        let mut left: Vec<_> = owners.all().map(Process::id).collect();
        left.sort_unstable();
        assert_eq!(left, processes[1..].iter().map(|process| process.id()).collect::<Vec<_>>());
        processes.into_iter().for_each(end);
    }

    #[test]
    fn a_countdown_keeps_its_pace_when_it_is_looked_at_late() {
        let mut countdown = Countdown { left: 10, interval: 100 };
        assert_eq!([4, 5, 1, 99, 1].map(|cycles| countdown.pass(cycles)), [false, false, true, false, true]);
        assert!(countdown.pass(250) && countdown.left == 50);
        let mut once = Countdown { left: 10, interval: 0 };
        assert_eq!([12, 12].map(|cycles| once.pass(cycles)), [true, false]);
    }

    #[test]
    fn a_timer_that_is_looked_at_late_counts_what_it_missed() {
        let mut timer = Timer::new(Tells::Nobody, 0, Measure::Time);
        assert_eq!(timer.take_times_due(1000), None);
        (timer.next_ns, timer.interval_ns) = (Some(100), 10);
        assert_eq!([99, 100, 105, 145].map(|now| timer.take_times_due(now)), [None, Some(1), None, Some(4)]);
        assert_eq!(timer.next_ns, Some(150));
        (timer.next_ns, timer.interval_ns) = (Some(200), 0);
        assert_eq!([250, 300].map(|now| timer.take_times_due(now)), [Some(1), None]);
    }
}
