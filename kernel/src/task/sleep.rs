use core::arch::naked_asm;
use core::ffi::c_int;

use super::queue::{QUEUE, is_on_a_cpu, ring};
use super::switch::{exit, switch};
use super::*;
use crate::cpu::{local_apic, start};
use crate::timer::{Deadline, NS_PER_MS};

const NO_LIMIT: u64 = 0;
const WAS_WOKEN: c_int = 1;
const WAITS_SHORTLY: c_int = 2;

/// The nearest time that a sleeper asked for, or 0. It spares the timer a walk over every task on every tick.
static NEXT_WAKE: AtomicU64 = AtomicU64::new(0);
/// The sleeper for whom a CPU has set its timer, so that one CPU does and not all of them.
static RINGS_FOR: AtomicU64 = AtomicU64::new(0);

fn wake_at_latest(ns: u64) {
    let nearer = |next: u64| (next == 0 || ns < next).then_some(ns);
    let _ = NEXT_WAKE.try_update(Relaxed, Relaxed, nearer);
}

/// `from` is the address that asked for the sleep. `ps` shows it, because it says what the task waits for.
pub fn block(until: u64, from: u64, forgets_wakes: bool) {
    if stop::pause_instead_of_sleeping() {
        return;
    }
    let _interrupts = NoInterrupts::new();
    let queue = QUEUE.lock();
    // SAFETY: the running task stays while it runs, and the lock guards the fields that other CPUs change.
    let task = unsafe { &mut *current() };
    if task.locks == 0 && core::mem::take(&mut task.stop_pending) != 0 {
        drop(queue);
        exit();
    }
    let mut until = until;
    if !forgets_wakes {
        match core::mem::take(&mut task.wake_pending) {
            0 => {}
            WAITS_SHORTLY => until = timer::ns() + NS_PER_MS,
            _ => return,
        }
    }
    task.wchan = from;
    task.wake_at = until;
    if until != NO_LIMIT {
        wake_at_latest(until);
        ring_for_the_next(timer::ns());
    }
    task.state = BLOCKED;
    drop(queue);
    // SAFETY: interrupts are off and the lock is free.
    unsafe { switch(0) };
}

/// The tasks that belong to one CPU must stay ready to run there, so they wait for interrupts instead of blocking.
fn sleep(ms: u64, from: u64) {
    if with_current(true, |task| task.pin_core >= 0) {
        let end = timer::ms() + ms;
        while timer::ms() < end {
            start::sleep_until_interrupt();
        }
        return;
    }
    block(timer::ns() + ms * NS_PER_MS, from, true);
}

/// Returns when something wakes this task. A wake-up that came since the last wait counts, so none is lost between
/// joining a list and calling this.
#[inline(always)]
#[cfg(not(test))]
pub fn wait() {
    // SAFETY: the callers hold no lock.
    unsafe { task_block() };
}

#[cfg(test)]
pub fn wait() {
    std::panic::panic_any(WouldWait);
}

#[cfg(test)]
pub struct WouldWait;

pub fn wait_only_shortly() {
    with_current((), |task| task.wake_pending = WAITS_SHORTLY);
}

pub fn look_again() {
    with_current((), |task| task.wake_pending = WAS_WOKEN);
}

/// The tasks that belong to one CPU must stay ready to run there.
pub fn can_block() -> bool {
    with_current(false, |task| task.pin_core < 0)
}

pub fn forget_wake() {
    with_current((), |task| task.wake_pending = 0);
}

pub fn sleep_ms(ms: u64) {
    sleep(ms, 0);
}

pub fn sleep_until_woken(most_ms: u64) {
    sleep_until(Deadline::after_ms(most_ms));
}

/// A wake-up ends it earlier.
pub fn sleep_until(end: Deadline) {
    if with_current(true, |task| task.pin_core >= 0) {
        start::sleep_until_interrupt();
    } else {
        block(end.ns().max(1), 0, false);
    }
}

unsafe extern "C" fn block_from(from: u64) {
    block(NO_LIMIT, from, false);
}

/// # Safety
/// The caller is a task that holds no lock.
#[unsafe(naked)]
unsafe extern "C" fn task_block() {
    naked_asm!("mov rdi, [rsp]", "jmp {}", sym block_from)
}

/// Another CPU may only now be choosing what to run instead of this task. Its stack is still in use then, so that CPU makes
/// it ready once it has let go of it.
pub fn wake_when_off(task: &mut Task) {
    task.wake_at = timer::ns().max(1);
    wake_at_latest(task.wake_at);
}

/// # Safety
/// `task` is null or allocated.
pub unsafe fn wake(task: *mut Task) {
    // SAFETY: passed on to the caller.
    let Some(task) = (unsafe { task.as_mut() }) else {
        local_apic::poke_an_idle_cpu(|_| true);
        return;
    };
    let is_ready = {
        let queue = QUEUE.lock();
        if task.state != BLOCKED {
            task.wake_pending = WAS_WOKEN;
        } else if is_on_a_cpu(task) {
            task.wake_pending = WAS_WOKEN;
            wake_when_off(task);
        } else {
            task.wake_pending = 0;
            queue.make_ready(task);
        }
        task.state == READY
    };
    if !local_apic::poke_an_idle_cpu(|cpu| task.may_run_on(cpu)) && is_ready {
        end_the_turn_of_one_ahead_of(task);
    }
}

/// A thread that runs looks for its signals only when something interrupts it, which can take until the next tick.
pub fn interrupt(task: *const Task) {
    let runs = |cpu: &Cpu| cpu.current.load(Acquire).cast_const() == task;
    CPUS.iter().take(cpu::count()).position(runs).map(local_apic::poke);
}

fn end_the_turn_of_one_ahead_of(task: &Task) {
    let now = timer::ns();
    let running = CPUS.iter().map(|cpu| cpu.current.load(Relaxed)).enumerate();
    // SAFETY: a task is not freed while it is a CPU's current one, and an old value only makes a worse choice.
    let running = running.filter_map(|(cpu, other)| Some((cpu, unsafe { other.as_ref() }?)));
    let ahead = running
        .filter(|&(cpu, other)| !core::ptr::eq(other, task) && task.may_run_on(cpu))
        .filter_map(|(cpu, other)| Some((other.is_ahead_of(task, now)?, cpu)));
    if let Some((_, cpu)) = ahead.max() {
        local_apic::poke(cpu);
    }
}

/// The regular ticks come once per millisecond, which would be the mean error of every sleep.
fn ring_for_the_next(now: u64) {
    // The clock stands still until that tick comes, and rings without an end would keep it out: they go before it.
    if timer::is_tick_overdue() {
        return RINGS_FOR.store(0, Relaxed);
    }
    let next = NEXT_WAKE.load(Relaxed);
    if next != 0 && RINGS_FOR.swap(next, Relaxed) != next && !local_apic::ring_in(next.saturating_sub(now)) {
        RINGS_FOR.store(0, Relaxed);
    }
}

/// The timer can ring a little too early by the clock, and must be set again then.
pub fn wake_sleepers_at_ring() {
    RINGS_FOR.store(0, Relaxed);
    wake_sleepers();
}

pub fn wake_sleepers() {
    let (next, now) = (NEXT_WAKE.load(Relaxed), timer::ns());
    if current().is_null() {
        return;
    }
    if next != 0 && now < next {
        return ring_for_the_next(now);
    }
    let queue = QUEUE.lock();
    let mut soonest = 0;
    // SAFETY: the queue is locked and the running task is on it.
    for task in unsafe { ring(current()) } {
        // SAFETY: tasks on the ring are not freed while the queue is locked.
        let task = unsafe { &mut *task };
        if task.state != BLOCKED || task.wake_at == 0 {
            continue;
        }
        if task.wake_at <= now && !is_on_a_cpu(task) {
            queue.make_ready(task);
            if !local_apic::poke_an_idle_cpu(|cpu| task.may_run_on(cpu)) {
                end_the_turn_of_one_ahead_of(task);
            }
        } else if soonest == 0 || task.wake_at < soonest {
            soonest = task.wake_at;
        }
    }
    NEXT_WAKE.store(soonest, Relaxed);
    ring_for_the_next(now);
}
