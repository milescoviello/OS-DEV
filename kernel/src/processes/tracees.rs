mod state;

use alloc::vec::Vec;
use core::ffi::c_int;
use core::sync::atomic::{AtomicU32, Ordering::*};

pub use state::{Details, REGISTERS, details_of};

use super::wait::{self, Event, Wanted, Who};
use super::{Process, TASKS_STAY, trace};
use crate::cpu::Registers;
use crate::lock::Lock;
use crate::signals::{self, Signal};
use crate::task::watchpoints::Hit;
use crate::task::{self, Task};
use crate::wait::Waiters;

pub const TRAP: c_int = 5;
const MARK_OF_CALLS: c_int = 0x80;
const STEP: u64 = 1 << 8;
const NO_CALL: u64 = u64::MAX;

const MARKS_CALLS: u32 = 1 << 0;
const SHOWS_FORKS: u32 = 1 << 1;
const SHOWS_WAITING_FORKS: u32 = 1 << 2;
const SHOWS_CLONES: u32 = 1 << 3;
const SHOWS_PROGRAMS: u32 = 1 << 4;
const SHOWS_END_OF_WAIT: u32 = 1 << 5;
const SHOWS_ENDS: u32 = 1 << 6;
const END_WITH_TRACER: u32 = 1 << 20;
pub const OPTIONS: u32 = 0x7F | END_WITH_TRACER;

const FORK: c_int = 1;
const WAITING_FORK: c_int = 2;
const CLONE: c_int = 3;
const PROGRAM: c_int = 4;
const END_OF_WAIT: c_int = 5;
const END: c_int = 6;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Goes {
    Freely,
    ToNextCall,
    OneStep,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Elsewhere,
    BeforeCall,
    AfterCall,
}

struct Stop {
    status: c_int,
    details: Option<Details>,
    part: Part,
}

pub struct Tracee {
    thread: c_int,
    process: Process,
    tracer: c_int,
    task: *mut Task,
    registers: *mut Registers,
    pub options: u32,
    pub message: u64,
    call: Option<u64>,
    goes: Goes,
    stop: Option<Stop>,
    ended: Option<c_int>,
    is_seen: bool,
    is_released: bool,
    given: c_int,
    child_event: Option<c_int>,
    waiters: Waiters,
}

// SAFETY: the registers and the task are only used while the thread is stopped here, and it goes on only after it has
// taken itself out of this state under the lock.
unsafe impl Send for Tracee {}

static TRACEES: Lock<Vec<Tracee>> = Lock::new(Vec::new());

fn mark_of(task: &Task) -> &AtomicU32 {
    // SAFETY: the field is aligned, and it is only used as an atomic.
    unsafe { AtomicU32::from_ptr((&raw const task.is_traced).cast_mut()) }
}

fn own_task() -> &'static Task {
    // SAFETY: the running task stays while it runs.
    unsafe { &*task::current() }
}

pub fn is_traced() -> bool {
    !task::current().is_null() && mark_of(own_task()).load(Relaxed) != 0
}

fn with_own<T>(run: impl FnOnce(&mut Tracee) -> T) -> Option<T> {
    let id = task::id();
    TRACEES.lock().iter_mut().find(|tracee| tracee.thread == id && tracee.ended.is_none()).map(run)
}

impl Tracee {
    fn new(tracer: c_int, process: Process, task: &mut Task, options: u32) -> Self {
        mark_of(task).store(1, Release);
        process.0.is_traced.store(true, Release);
        Self {
            thread: task.id,
            process,
            tracer,
            task,
            registers: core::ptr::null_mut(),
            options,
            message: 0,
            call: None,
            goes: Goes::Freely,
            stop: None,
            ended: None,
            is_seen: false,
            is_released: false,
            given: 0,
            child_event: None,
            waiters: Waiters::new(),
        }
    }

    fn does(&self, option: u32) -> bool {
        self.options & option != 0
    }

    pub fn process(&self) -> Process {
        self.process
    }

    pub fn details(&self) -> Option<Details> {
        self.stop.as_ref()?.details
    }

    pub fn set_details(&mut self, details: Details) {
        if let Some(stop) = &mut self.stop {
            stop.details = Some(details);
        }
    }

    pub fn part(&self) -> Part {
        self.stop.as_ref().map_or(Part::Elsewhere, |stop| stop.part)
    }

    pub fn go_on(&mut self, goes: Goes, signal: c_int) {
        (self.goes, self.given, self.stop) = (goes, signal, None);
        self.waiters.wake();
    }

    pub fn release(&mut self, signal: c_int) {
        self.is_released = true;
        self.go_on(Goes::Freely, signal);
    }
}

fn unmark(tracees: &[Tracee], leaving: &Tracee) {
    // SAFETY: the entry goes before its task is freed.
    mark_of(unsafe { &*leaving.task }).store(0, Release);
    let has_more = tracees.iter().any(|other| other.process == leaving.process && other.thread != leaving.thread);
    leaving.process.0.is_traced.store(has_more, Release);
}

fn remove(tracees: &mut Vec<Tracee>, thread: c_int) {
    if let Some(index) = tracees.iter().position(|tracee| tracee.thread == thread && tracee.ended.is_none()) {
        unmark(tracees, &tracees[index]);
        tracees.swap_remove(index);
    }
}

fn tell(tracer: c_int, event: Event) {
    let Some(tracer) = Process::find(tracer) else { return };
    wait::has_news(tracer);
    if let Some(process) = Process::current().filter(|_| !signals::ignores_stops(tracer)) {
        signals::send(tracer, wait::news_of(process, event));
    }
}

fn wait_for_tracer() -> c_int {
    let process = Process::current();
    loop {
        {
            let mut tracees = TRACEES.lock();
            let id = task::id();
            let Some(own) = tracees.iter_mut().find(|tracee| tracee.thread == id) else { return 0 };
            own.waiters.leave();
            if process.is_none_or(Process::is_ending) {
                own.stop = None;
                return 0;
            }
            if own.stop.is_none() {
                let given = own.given;
                // SAFETY: these are the running task's own registers.
                if let Some(registers) = unsafe { own.registers.as_mut() } {
                    let step = if own.goes == Goes::OneStep { STEP } else { 0 };
                    registers.rflags = registers.rflags & !STEP | step;
                }
                if own.is_released {
                    remove(&mut tracees, id);
                }
                return given;
            }
            own.waiters.join();
        }
        task::block();
    }
}

fn stop(status: c_int, details: Option<Details>, part: Part) -> c_int {
    let tracer = with_own(|own| {
        own.stop = Some(Stop { status, details, part });
        (own.is_seen, own.given) = (false, 0);
        own.tracer
    });
    let Some(tracer) = tracer else { return 0 };
    tell(tracer, Event::Trapped(status & 0x7F));
    wait_for_tracer()
}

fn stop_for_event(event: c_int, message: u64) {
    with_own(|own| own.message = message);
    stop(TRAP | event << 8, Some(details_of(TRAP, TRAP | event << 8, [0; 2])), Part::Elsewhere);
}

pub fn show_signal(registers: &mut Registers, signal: c_int, details: Details) -> c_int {
    with_own(|own| own.registers = registers);
    stop(signal, Some(details), Part::Elsewhere)
}

pub fn stop_with_group(signal: c_int) {
    stop(signal, None, Part::Elsewhere);
}

pub fn show_step(registers: &mut Registers) {
    const TRACE_TRAP: c_int = 2;
    show_trap(registers, TRACE_TRAP, registers.rip);
}

/// An instruction that is watched would be hit again without this flag of the CPU.
pub fn show_hit(registers: &mut Registers, hit: &Hit) {
    const HARDWARE_TRAP: c_int = 4;
    const RESUMES: u64 = 1 << 16;
    if hit.is_before_instruction {
        registers.rflags |= RESUMES;
    }
    show_trap(registers, HARDWARE_TRAP, hit.address);
}

fn show_trap(registers: &mut Registers, code: c_int, address: u64) {
    registers.rflags &= !STEP;
    let details = details_of(TRAP, code, [address, 0]);
    task::enter_kernel();
    let given = show_signal(registers, TRAP, details);
    signals::give(registers, given);
    task::leave_kernel();
}

fn stop_at_call(part: Part) {
    let mark = with_own(|own| if own.does(MARKS_CALLS) { MARK_OF_CALLS } else { 0 }).unwrap_or(0);
    let given = stop(TRAP | mark, Some(details_of(TRAP, TRAP | mark, [0; 2])), part);
    if let Some(signal) = Signal::new(given) {
        signals::send_to_own_thread(signal);
    }
}

pub fn before_call(registers: &mut Registers) -> bool {
    const NOT_THERE_YET: u64 = -38i64 as u64;
    let call = registers.rax;
    let goes = with_own(|own| {
        (own.call, own.registers) = (Some(call), &raw mut *registers);
        own.goes
    });
    if goes != Some(Goes::ToNextCall) {
        return true;
    }
    registers.rax = NOT_THERE_YET;
    stop_at_call(Part::BeforeCall);
    let call = with_own(|own| own.call).flatten().unwrap_or(call);
    let is_made = call != NO_CALL && !Process::current().is_none_or(Process::is_ending);
    if is_made {
        registers.rax = call;
    }
    is_made
}

pub fn after_call(registers: &mut Registers) {
    let was_shown = with_own(|own| own.call.is_some()).unwrap_or(false);
    match with_own(|own| own.goes) {
        Some(Goes::ToNextCall) if was_shown => stop_at_call(Part::AfterCall),
        Some(Goes::OneStep) => show_step(registers),
        _ => {}
    }
    with_own(|own| own.call = None);
}

pub fn expect_child(flags: u64) {
    const PARENT_WAITS: u64 = 0x4000;
    const SIGNAL_AT_END: u64 = 0xFF;
    let (event, option) = match () {
        () if flags & PARENT_WAITS != 0 => (WAITING_FORK, SHOWS_WAITING_FORKS),
        () if flags & SIGNAL_AT_END == signals::CHILD.number() as u64 => (FORK, SHOWS_FORKS),
        () => (CLONE, SHOWS_CLONES),
    };
    with_own(|own| own.child_event = own.does(option).then_some(event));
}

pub fn inherit(process: Process, child: &mut Task) {
    if !is_traced() {
        return;
    }
    let new = with_own(|own| own.child_event.map(|_| (own.tracer, own.options))).flatten();
    let Some((tracer, options)) = new else { return };
    let mut tracees = TRACEES.lock();
    if tracees.try_reserve(1).is_err() {
        return;
    }
    tracees.push(Tracee::new(tracer, process, child, options));
    drop(tracees);
    signals::mark_for(child, signals::STOP);
}

pub fn show_child(id: c_int) {
    if is_traced()
        && let Some(event) = with_own(|own| own.child_event.take()).flatten()
    {
        stop_for_event(event, id as u64);
    }
}

pub fn show_end_of_wait(id: c_int) {
    if is_traced() && with_own(|own| own.does(SHOWS_END_OF_WAIT)) == Some(true) {
        stop_for_event(END_OF_WAIT, id as u64);
    }
}

pub fn show_program(id_before: c_int) {
    if with_own(|own| own.does(SHOWS_PROGRAMS)) == Some(true) {
        stop_for_event(PROGRAM, id_before as u64);
    } else if let Some(trap) = Signal::new(TRAP) {
        signals::send_to_own_thread(trap);
    }
}

pub fn show_end(status: c_int) {
    if is_traced() && with_own(|own| own.does(SHOWS_ENDS)) == Some(true) {
        stop_for_event(END, status as u64);
    }
}

fn end_entries(status: c_int, does_end: impl Fn(&Tracee) -> bool) {
    let mut tracers = Vec::new();
    for tracee in TRACEES.lock().iter_mut().filter(|tracee| tracee.ended.is_none() && does_end(tracee)) {
        (tracee.ended, tracee.stop, tracee.is_seen) = (Some(status), None, false);
        // SAFETY: the task is freed only after it was forgotten here.
        mark_of(unsafe { &*tracee.task }).store(0, Release);
        if tracers.try_reserve(1).is_ok() && !tracers.contains(&tracee.tracer) {
            tracers.push(tracee.tracer);
        }
    }
    tracers.into_iter().for_each(|tracer| tell(tracer, Event::of_status(status)));
}

pub fn thread_ends(status: c_int) {
    if is_traced() {
        let id = task::id();
        end_entries(status, |tracee| tracee.thread == id);
    }
}

pub fn threads_end(process: Process, id_before: c_int) {
    if !process.is_traced() {
        return;
    }
    end_entries(0, |tracee| tracee.process == process && tracee.thread != id_before);
    let mut tracees = TRACEES.lock();
    tracees.retain(|tracee| tracee.ended.is_none() || tracee.thread != process.id());
    if let Some(own) = tracees.iter_mut().find(|tracee| tracee.thread == id_before && tracee.ended.is_none()) {
        own.thread = process.id();
    }
}

pub fn process_ends(process: Process, status: c_int) {
    if process.is_traced() {
        let is_parent = |tracee: &Tracee| tracee.tracer == process.parent() && tracee.thread == process.id();
        TRACEES.lock().retain(|tracee| tracee.process != process || tracee.ended.is_some() || !is_parent(tracee));
        end_entries(status, |tracee| tracee.process == process);
        process.0.is_traced.store(false, Release);
    }
    release_all_of(process);
}

fn release_all_of(tracer: Process) {
    let id = tracer.id();
    let mut victims = Vec::new();
    {
        let mut tracees = TRACEES.lock();
        tracees.retain(|tracee| tracee.tracer != id || tracee.ended.is_none());
        while let Some(index) = tracees.iter().position(|tracee| tracee.tracer == id && !tracee.is_released) {
            let tracee = &mut tracees[index];
            if tracee.does(END_WITH_TRACER) && victims.try_reserve(1).is_ok() {
                victims.push(tracee.process);
            }
            if tracee.stop.is_some() {
                tracee.release(0);
            } else {
                let thread = tracee.thread;
                remove(&mut tracees, thread);
            }
        }
    }
    victims.into_iter().for_each(|victim| victim.kill_by(signals::KILL.number()));
}

pub fn forget(task: *mut Task) {
    TRACEES.lock().iter_mut().for_each(|tracee| tracee.waiters.forget(task));
}

fn is_wanted(tracee: &Tracee, tracer: Process, who: Who) -> bool {
    let is_it = match who {
        Who::Any => true,
        Who::One(id) => tracee.thread == id,
        Who::Group(group) => tracee.process.group() == group,
    };
    is_it && tracee.tracer == tracer.id() && !tracee.is_released
}

pub fn next_news(tracer: Process, wanted: &Wanted) -> Option<Option<(c_int, Event)>> {
    let mut tracees = TRACEES.lock();
    let mut has_any = false;
    for index in 0..tracees.len() {
        let tracee = &mut tracees[index];
        if !is_wanted(tracee, tracer, wanted.who) {
            continue;
        }
        has_any = true;
        let id = tracee.thread;
        if let Some(status) = tracee.ended.filter(|_| wanted.sees_ends) {
            if !wanted.stays {
                tracees.swap_remove(index);
            }
            return Some(Some((id, Event::of_status(status))));
        }
        if let Some(stop) = tracee.stop.as_ref().filter(|_| wanted.sees_traps && !tracee.is_seen) {
            let status = stop.status;
            tracee.is_seen = !wanted.stays;
            return Some(Some((id, Event::Trapped(status))));
        }
    }
    has_any.then_some(None)
}

pub fn trace_me(own: Process) -> Option<()> {
    if is_traced() {
        return None;
    }
    let mut tracees = TRACEES.lock();
    tracees.try_reserve(1).ok()?;
    // SAFETY: the running task stays while it runs.
    let task = unsafe { &mut *task::current() };
    tracees.push(Tracee::new(own.parent(), own, task, 0));
    Some(())
}

pub enum Refused {
    NotThere,
    NotAllowed,
}

fn find_task(id: c_int) -> Option<(Process, *mut Task)> {
    Process::alive().find_map(|process| {
        // SAFETY: the caller keeps the tasks.
        process.tasks().find(|&task| unsafe { (*task).id } == id).map(|task| (process, task))
    })
}

pub fn attach(tracer: Process, id: c_int) -> Result<(), Refused> {
    let mut tracees = TRACEES.lock();
    let _tasks_stay = TASKS_STAY.lock();
    let (process, task) = find_task(id).filter(|(process, _)| process.is_linux()).ok_or(Refused::NotThere)?;
    // SAFETY: the task stays while the lock is held, and only fields that are atomic or its own number are used.
    let task = unsafe { &mut *task };
    if process == tracer || mark_of(task).load(Acquire) != 0 || !trace::may_look_into(tracer, process) {
        return Err(Refused::NotAllowed);
    }
    tracees.try_reserve(1).map_err(|_| Refused::NotAllowed)?;
    tracees.push(Tracee::new(tracer.id(), process, task, 0));
    signals::mark_for(task, signals::STOP);
    Ok(())
}

fn find_stopped(tracees: &mut [Tracee], tracer: Process, id: c_int) -> Option<&mut Tracee> {
    tracees.iter_mut().find(|tracee| is_wanted(tracee, tracer, Who::One(id)) && tracee.stop.is_some())
}

/// The state of a thread is only complete in memory once it has left its CPU, which takes it a moment.
pub fn with_stopped<T>(tracer: Process, id: c_int, run: impl FnOnce(&mut Tracee) -> T) -> Option<T> {
    loop {
        {
            let mut tracees = TRACEES.lock();
            let tracee = find_stopped(&mut tracees, tracer, id)?;
            // SAFETY: a stopped thread is not freed before it has left this state under the lock.
            if unsafe { task::is_off_its_stack(tracee.task) } {
                return Some(run(tracee));
            }
        }
        task::give_way();
    }
}

pub fn tracer_of(thread: c_int) -> c_int {
    let tracees = TRACEES.lock();
    let is_it = |tracee: &&Tracee| tracee.thread == thread && tracee.ended.is_none();
    tracees.iter().find(is_it).map_or(0, |tracee| tracee.tracer)
}

pub fn is_stopped(thread: c_int) -> bool {
    TRACEES.lock().iter().any(|tracee| tracee.thread == thread && tracee.stop.is_some())
}
