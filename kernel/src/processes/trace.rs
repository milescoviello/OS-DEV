use core::ffi::{c_int, c_long};
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::capabilities::Capability::LookIntoAnyone;
use super::{MOST, Process, identity, tracees};
use crate::cpu::Registers;
use crate::lock::Lock;
use crate::memory::PAGE;
use crate::signals::{self, Signal};
use crate::task::{self, Task, watchpoints};
use crate::wait::{Waiters, wait_until_signal};
use crate::{mappings, user};

const TRAP: c_int = 5;
const STEP: u64 = 1 << 8;
const MOST_STEPS: usize = 64;
const MOST_CALLS: usize = 128;

pub type Call = [u64; 4];

#[derive(Clone, Copy)]
struct Answer {
    runs_call: bool,
    result: i64,
}

struct Trace {
    is_traced: bool,
    stopped_by: Option<c_int>,
    stops_after_step: bool,
    supervised: [bool; MOST_CALLS],
    call: Option<Call>,
    answer: Option<Answer>,
    steps: [u64; MOST_STEPS],
    steps_taken: usize,
    steps_left: usize,
    /// The other process, which waits for this one to stop or to make a supervised call.
    watchers: Waiters,
    own: Waiters,
}

static TRACES: [Lock<Trace>; MOST] = [const { Lock::new(Trace::NONE) }; MOST];
static IS_LOGGED: [AtomicBool; MOST] = [const { AtomicBool::new(false) }; MOST];

impl Trace {
    const NONE: Self = Self {
        is_traced: false,
        stopped_by: None,
        stops_after_step: false,
        supervised: [false; MOST_CALLS],
        call: None,
        answer: None,
        steps: [0; MOST_STEPS],
        steps_taken: 0,
        steps_left: 0,
        watchers: Waiters::new(),
        own: Waiters::new(),
    };

    fn go_on(&mut self) {
        self.stopped_by = None;
        self.own.wake();
    }
}

fn trace(process: Process) -> &'static Lock<Trace> {
    &TRACES[process.slot()]
}

pub fn start(process: Process) {
    let mut trace = trace(process).lock();
    trace.watchers.wake();
    *trace = Trace::NONE;
    IS_LOGGED[process.slot()].store(false, Relaxed);
}

pub fn forget(task: *mut Task) {
    for trace in &TRACES {
        let mut trace = trace.lock();
        trace.watchers.forget(task);
        trace.own.forget(task);
    }
}

pub fn set_logged(process: Process, is_logged: bool) {
    IS_LOGGED[process.slot()].store(is_logged, Relaxed);
}

/// Waits until `take` finds something. A process that is about to end does not wait for anyone.
fn wait_as<T>(process: Process, mut take: impl FnMut(&mut Trace) -> Option<T>) -> Option<T> {
    loop {
        {
            let mut trace = trace(process).lock();
            trace.own.leave();
            let taken = take(&mut trace);
            if taken.is_some() || process.is_ending() {
                return taken;
            }
            trace.own.join();
        }
        task::block();
    }
}

fn stop(process: Process, signal: c_int) {
    {
        let mut trace = trace(process).lock();
        trace.stopped_by = Some(signal);
        trace.watchers.wake();
    }
    wait_as(process, |trace| trace.stopped_by.is_none().then_some(()));
    trace(process).lock().stopped_by = None;
}

fn watch<T>(process: Process, mut find: impl FnMut(&mut Trace) -> Option<T>) -> Option<T> {
    let found = wait_until_signal(trace(process), |trace, may_wait| {
        trace.watchers.leave();
        let found = find(trace);
        if found.is_none() && !process.is_ending() {
            trace.watchers.join_if(may_wait);
            return None;
        }
        Some(found)
    });
    found.flatten()
}

/// One call at a time: another thread of the process waits until the call before was answered.
fn ask_supervisor(process: Process, call: Call) -> Option<Answer> {
    wait_as(process, |trace| {
        if trace.call.is_some() || trace.answer.is_some() {
            return None;
        }
        trace.call = Some(call);
        trace.watchers.wake();
        Some(())
    })?;
    let answer = wait_as(process, |trace| {
        let answer = trace.answer.take()?;
        trace.call = None;
        trace.own.wake();
        Some(answer)
    });
    if answer.is_none() {
        trace(process).lock().call = None;
    }
    answer
}

pub fn read_memory(process: Process, address: u64, out: &mut [u8]) -> usize {
    let mut len = 0;
    while len < out.len() {
        let at = address.wrapping_add(len as u64);
        let part = ((PAGE - at % PAGE) as usize).min(out.len() - len);
        if mappings::read_other(process, at, &mut out[len..][..part]).is_none() {
            break;
        }
        len += part;
    }
    len
}

pub fn write_memory(process: Process, address: u64, data: &[u8], is_forced: bool) -> usize {
    let mut len = 0;
    while len < data.len() {
        let at = address.wrapping_add(len as u64);
        let part = ((PAGE - at % PAGE) as usize).min(data.len() - len);
        if mappings::write_other(process, at, &data[len..][..part], is_forced).is_none() {
            break;
        }
        len += part;
    }
    len
}

pub fn may_look_into(own: Process, other: Process) -> bool {
    let who = identity::of(own);
    let is_open = !other.is_private() || who.can(LookIntoAnyone);
    own == other || is_open && who.may_look_into(&identity::of(other))
}

fn exchange_with_close(id: c_int, address: u64, own: u64, len: u64, is_write: bool) -> Option<u64> {
    let current = Process::current()?;
    exchange(
        Process::find(id).filter(|other| other.is_close_to(current) && may_look_into(current, *other))?,
        address,
        own,
        len,
        is_write,
    )
}

/// The caller's own memory is only touched while neither space is locked, so everything goes through a page here.
pub fn exchange(other: Process, address: u64, own: u64, len: u64, is_write: bool) -> Option<u64> {
    let mut done = 0;
    let mut page = [0; PAGE as usize];
    while done < len {
        let part = &mut page[..(len - done).min(PAGE) as usize];
        let moved = if is_write {
            user::read(own + done, part).then(|| write_memory(other, address.wrapping_add(done), part, false))?
        } else {
            let read = read_memory(other, address.wrapping_add(done), part);
            user::write(own + done, &part[..read]).then_some(read)?
        };
        done += moved as u64;
        if moved < part.len() {
            break;
        }
    }
    Some(done)
}

/// # Safety
/// The process is stopped, so it does not use its registers.
unsafe fn registers_of<'a>(process: Process) -> Option<&'a mut Registers> {
    // SAFETY: passed on to the caller. A stopped process keeps its first task.
    unsafe { process.main_task().as_ref()?.uframe.as_mut() }
}

fn set_registers(process: Process, address: u64) -> Option<()> {
    const CHANGEABLE: u64 = 0x0CD5;
    const ALWAYS_SET: u64 = 0x202;
    let mut words = [0; size_of::<Registers>() / 8];
    user::read_words(address, &mut words).then_some(())?;
    // SAFETY: the registers are plain numbers.
    let new = unsafe { core::mem::transmute::<[u64; size_of::<Registers>() / 8], Registers>(words) };
    // SAFETY: the caller checked that it is stopped.
    let now = unsafe { registers_of(process) }?;
    let rflags = new.rflags & CHANGEABLE | ALWAYS_SET;
    *now = Registers { cs: now.cs, ss: now.ss, int_no: now.int_no, err_code: now.err_code, rflags, ..new };
    Some(())
}

fn get_registers(process: Process, address: u64) -> Option<()> {
    // SAFETY: the caller checked that it is stopped.
    let now = unsafe { registers_of(process) }?;
    // SAFETY: the registers are plain numbers, and stay while the process is stopped.
    let words = unsafe { &*core::ptr::from_mut(now).cast::<[u64; size_of::<Registers>() / 8]>() };
    user::write_words(address, words).then_some(())
}

fn control(process: Process, request: c_long, address: u64, data: u64) -> Option<c_long> {
    const READ_WORD: c_long = 1;
    const WRITE_WORD: c_long = 2;
    const GET_REGISTERS: c_long = 3;
    const SET_REGISTERS: c_long = 4;
    const GO_ON: c_long = 5;
    const GO_ONE_STEP: c_long = 7;
    {
        let trace = trace(process).lock();
        (trace.is_traced && trace.stopped_by.is_some()).then_some(())?;
    }
    match request {
        READ_WORD => {
            let mut word = [0; 8];
            (read_memory(process, address, &mut word) == word.len()).then(|| c_long::from_ne_bytes(word))
        }
        WRITE_WORD => (write_memory(process, address, &data.to_ne_bytes(), false) == size_of::<u64>()).then_some(0),
        GET_REGISTERS => get_registers(process, address).map(|()| 0),
        SET_REGISTERS => set_registers(process, address).map(|()| 0),
        GO_ON => {
            trace(process).lock().go_on();
            Some(0)
        }
        GO_ONE_STEP => {
            // SAFETY: it is stopped, as checked above.
            unsafe { registers_of(process) }?.rflags |= STEP;
            let mut trace = trace(process).lock();
            trace.stops_after_step = true;
            trace.go_on();
            Some(0)
        }
        _ => None,
    }
}

fn on_step(process: Process, registers: &mut Registers) {
    let stops = {
        let mut trace = trace(process).lock();
        let stops = trace.is_traced && core::mem::take(&mut trace.stops_after_step);
        if !stops && trace.steps_left > 0 {
            let place = trace.steps_taken;
            trace.steps[place] = registers.rip;
            trace.steps_taken += 1;
            trace.steps_left -= 1;
        }
        let goes_on = !stops && trace.steps_left > 0;
        registers.rflags = if goes_on { registers.rflags | STEP } else { registers.rflags & !STEP };
        stops
    };
    if stops {
        stop(process, TRAP);
    }
}

pub fn step_was_taken(registers: &mut Registers) {
    let hit = watchpoints::take_hit();
    if tracees::is_traced() {
        return match hit {
            Some(hit) => tracees::show_hit(registers, &hit),
            None => tracees::show_step(registers),
        };
    }
    match Process::current() {
        Some(process) => on_step(process, registers),
        None => registers.rflags &= !STEP,
    }
}

/// The kernel reads and writes the memory of programs for them, and the CPU stops there, too.
pub fn note_hit_by_kernel() {
    if watchpoints::take_hit().is_some()
        && let Some(trap) = Signal::new(TRAP)
    {
        signals::send_to_own_thread(trap);
    }
}

pub fn steps(process: Process, out: &mut [u64]) -> usize {
    let trace = trace(process).lock();
    let len = trace.steps_taken.min(out.len());
    out[..len].copy_from_slice(&trace.steps[..len]);
    len
}

pub fn is_logged(process: Process) -> bool {
    IS_LOGGED[process.slot()].load(Relaxed)
}

/// Says if somebody traces the process, who has now seen the signal and let the process go on.
pub fn shows_signal(process: Process, signal: c_int) -> bool {
    let is_traced = trace(process).lock().is_traced;
    if is_traced {
        stop(process, signal);
    }
    is_traced
}

/// The supervisor's answer, if there is one and it did not leave the call to the kernel.
pub fn ask_about(process: Process, call: Call) -> Option<i64> {
    let is_supervised = trace(process).lock().supervised.get(call[0] as usize).copied().unwrap_or(false);
    is_supervised.then_some(())?;
    ask_supervisor(process, call).filter(|answer| !answer.runs_call).map(|answer| answer.result)
}

pub fn wait_for_call(id: c_int) -> Option<Option<Call>> {
    let process = Process::find(id)?;
    Some(watch(process, |trace| trace.call.filter(|_| trace.answer.is_none())))
}

pub fn start_steps(process: Process, registers: &mut Registers, count: c_int) -> c_int {
    let count = (count.max(1) as usize).min(MOST_STEPS);
    let mut trace = trace(process).lock();
    (trace.steps_taken, trace.steps_left) = (0, count);
    registers.rflags |= STEP;
    count as c_int
}

pub fn ptrace(request: c_long, id: c_int, address: u64, data: u64) -> c_long {
    const TRACE_ME: c_long = 0;
    const WAIT: c_long = 6;
    let Some(current) = Process::current() else { return -1 };
    if request == TRACE_ME {
        trace(current).lock().is_traced = true;
        return 0;
    }
    let child = Process::find(id).filter(|child| child.parent() == current.id());
    match child {
        Some(child) if request == WAIT => watch(child, |trace| trace.stopped_by).map_or(-1, c_long::from),
        Some(child) => control(child, request, address, data).unwrap_or(-1),
        None => -1,
    }
}

pub fn process_vm_read(id: c_int, address: u64, own: u64, len: u64) -> c_long {
    exchange_with_close(id, address, own, len, false).map_or(-1, |len| len as c_long)
}

pub fn process_vm_write(id: c_int, address: u64, own: u64, len: u64) -> c_long {
    exchange_with_close(id, address, own, len, true).map_or(-1, |len| len as c_long)
}

pub fn watch_calls_of(call: c_int) -> c_long {
    let place = usize::try_from(call).ok().filter(|&call| call < MOST_CALLS);
    let armed = place.zip(Process::current()).map(|(call, process)| trace(process).lock().supervised[call] = true);
    if armed.is_some() { 0 } else { -1 }
}

pub fn answer_call(id: c_int, runs_call: c_int, result: c_long) -> c_long {
    let Some(process) = Process::find(id) else { return -1 };
    let mut trace = trace(process).lock();
    if trace.call.is_none() || trace.answer.is_some() {
        return -1;
    }
    trace.answer = Some(Answer { runs_call: runs_call != 0, result });
    trace.own.wake();
    0
}
