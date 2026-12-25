pub mod account;
pub mod float_state;
#[cfg(not(test))]
mod lock_test;
pub mod new;
mod queue;
mod sleep;
mod stop;
mod switch;
#[cfg(test)]
mod tests;
pub mod thread_pointer;
pub mod threads;

use core::ffi::{CStr, c_char, c_int};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicI32, AtomicPtr, AtomicU64, Ordering::*};

use capi::export;

pub use account::{count_tick, sample_load, watch_stack};
pub use float_state::use_whole as use_whole_float_state;
pub use new::adopt_this_cpu;
#[cfg(test)]
pub use sleep::WouldWait;
pub use sleep::{do_not_wait, forget_wake, sleep_ms, sleep_until_woken, wait as block, wake, wake_sleepers};
pub use stop::{enter_kernel, free_gone, is_gone, leave_kernel, report, resume, stop};
pub use switch::{change_tables, exit, give_way, give_way_to_all, tick};
pub use thread_pointer::{REPAIRS, repair as repair_thread_pointer};

use crate::bindings::{
    task_state_t, task_state_t_TASK_BLOCKED, task_state_t_TASK_DEAD, task_state_t_TASK_READY,
    task_state_t_TASK_RUNNING, task_state_t_TASK_STOPPED, task_t,
};
use crate::cpu::{self, MOST_CPUS};
use crate::lock::NoInterrupts;
use crate::timer;

pub type Task = task_t;

const READY: task_state_t = task_state_t_TASK_READY;
const RUNNING: task_state_t = task_state_t_TASK_RUNNING;
const BLOCKED: task_state_t = task_state_t_TASK_BLOCKED;
const DEAD: task_state_t = task_state_t_TASK_DEAD;
const STOPPED: task_state_t = task_state_t_TASK_STOPPED;

const NORMAL: c_int = 0;
const FIRST_IN_FIRST_OUT: c_int = 1;
const ROUND_ROBIN: c_int = 2;
const ROUND_TICKS: c_int = 5;
const REAL_TIME_PRIORITIES: core::ops::RangeInclusive<c_int> = 1..=99;

const NICE: core::ops::RangeInclusive<c_int> = -20..=19;
const NORMAL_WEIGHT: u32 = 1024;
const WEIGHTS: [u32; 40] = [
    88761, 71755, 56483, 46273, 36291, 29154, 23254, 18705, 14949, 11916, 9548, 7620, 6100, 4904, 3906, 3121, 2501,
    1991, 1586, 1277, 1024, 820, 655, 526, 423, 335, 272, 215, 172, 137, 110, 87, 70, 56, 45, 36, 29, 23, 18, 15,
];

/// A task's registers are saved only after another task is chosen. Until the switch is over, `before`, `leaving` and
/// `dying` keep other CPUs from running it, or freeing its stack, too early.
struct Cpu {
    current: AtomicPtr<Task>,
    before: AtomicPtr<Task>,
    leaving: AtomicPtr<Task>,
    dying: AtomicPtr<Task>,
    idle: AtomicPtr<Task>,
    root: AtomicU64,
    user_ms: AtomicU64,
    system_ms: AtomicU64,
}

impl Cpu {
    const fn new() -> Self {
        Self {
            current: AtomicPtr::new(null_mut()),
            before: AtomicPtr::new(null_mut()),
            leaving: AtomicPtr::new(null_mut()),
            dying: AtomicPtr::new(null_mut()),
            idle: AtomicPtr::new(null_mut()),
            root: AtomicU64::new(0),
            user_ms: AtomicU64::new(0),
            system_ms: AtomicU64::new(0),
        }
    }

    fn uses(&self, task: *mut Task) -> bool {
        [&self.current, &self.leaving, &self.before, &self.dying].iter().any(|slot| slot.load(Acquire) == task)
    }
}

static CPUS: [Cpu; MOST_CPUS] = [const { Cpu::new() }; MOST_CPUS];

fn this_cpu() -> &'static Cpu {
    &CPUS[cpu::this()]
}

/// Which CPU this is and which task it runs are read with interrupts off: a task that moves to another CPU between the
/// two would get that CPU's old task.
pub fn current() -> *mut Task {
    let _interrupts = NoInterrupts::new();
    this_cpu().current.load(Relaxed)
}

/// # Safety
/// `task` is null or allocated.
pub unsafe fn has_ended(task: *mut Task) -> bool {
    // SAFETY: passed on to the caller. The CPU that ran the task sets the flag last, after it left the stack.
    !task.is_null()
        && unsafe { (*task).state == DEAD && AtomicI32::from_ptr(&raw mut (*task).off_cpu).load(Acquire) != 0 }
}

/// # Safety
/// `task` is null or allocated.
pub unsafe fn is_alive(task: *mut Task) -> bool {
    // SAFETY: passed on to the caller.
    unsafe { task.as_ref() }.is_some_and(|task| task.state != DEAD)
}

#[cfg(test)]
pub fn set_current(task: *mut Task) {
    this_cpu().current.store(task, Relaxed);
}

fn with_current<T>(or: T, read: impl FnOnce(&mut Task) -> T) -> T {
    // SAFETY: the running task stays while it runs, and only it changes the fields that these callers use.
    unsafe { current().as_mut() }.map_or(or, read)
}

pub fn count_lock(change: c_int) {
    with_current((), |task| task.locks += change);
}

fn set_nice(nice: c_int) -> c_int {
    with_current(0, |task| {
        task.nice = nice.clamp(*NICE.start(), *NICE.end());
        task.weight = WEIGHTS[(task.nice - NICE.start()) as usize];
        task.nice
    })
}

fn set_policy(policy: c_int, priority: c_int) -> c_int {
    with_current(-1, |task| {
        match policy {
            NORMAL => {
                task.policy = NORMAL;
                task.rt_priority = 0;
                queue::catch_up(task);
            }
            FIRST_IN_FIRST_OUT | ROUND_ROBIN => {
                task.policy = policy;
                task.rt_priority = priority.clamp(*REAL_TIME_PRIORITIES.start(), *REAL_TIME_PRIORITIES.end());
                task.rt_ticks = ROUND_TICKS;
            }
            _ => return -1,
        }
        0
    })
}

fn priorities(policy: c_int) -> Option<core::ops::RangeInclusive<c_int>> {
    match policy {
        NORMAL => Some(0..=0),
        FIRST_IN_FIRST_OUT | ROUND_ROBIN => Some(REAL_TIME_PRIORITIES),
        _ => None,
    }
}

fn online() -> u32 {
    (1 << cpu::count().clamp(1, MOST_CPUS)) - 1
}

fn set_affinity(mask: u32) -> c_int {
    let mask = mask & online();
    let is_set = with_current(false, |task| {
        if mask != 0 {
            task.affinity = mask;
        }
        mask != 0
    });
    if !is_set {
        return -1;
    }
    if mask >> cpu::this() & 1 == 0 {
        give_way();
    }
    0
}

pub struct Usage {
    pub user_ms: u64,
    pub system_ms: u64,
    pub waits: u64,
    pub interruptions: u64,
}

pub fn usage() -> Usage {
    let none = Usage { user_ms: 0, system_ms: 0, waits: 0, interruptions: 0 };
    with_current(none, |task| Usage {
        user_ms: task.utime_ms,
        system_ms: task.stime_ms,
        waits: task.nvcsw,
        interruptions: task.nivcsw,
    })
}

pub fn turn_ms() -> i64 {
    i64::from(ROUND_TICKS) * timer::TICK_MS as i64
}

pub fn id() -> c_int {
    with_current(0, |task| task.id)
}

pub fn task_get_nice() -> c_int {
    with_current(0, |task| task.nice)
}

pub fn task_set_sched(policy: c_int, priority: c_int) -> c_int {
    set_policy(policy, priority)
}

pub fn task_get_sched() -> c_int {
    with_current(-1, |task| task.policy)
}

pub fn task_get_sched_priority() -> c_int {
    with_current(-1, |task| task.rt_priority)
}

pub fn task_sched_get_priority_max(policy: c_int) -> c_int {
    priorities(policy).map_or(-1, |range| *range.end())
}

pub fn task_sched_get_priority_min(policy: c_int) -> c_int {
    priorities(policy).map_or(-1, |range| *range.start())
}

pub fn task_set_affinity(mask: u32) -> c_int {
    set_affinity(mask)
}

pub fn task_get_affinity() -> u32 {
    with_current(0, |task| task.affinity & online())
}

pub fn task_set_robust(list: u64) {
    with_current((), |task| task.robust = list)
}

export! {
    fn task_self() -> *mut Task { current() }
    fn task_current_id() -> c_int { id() }
    fn task_set_nice(nice: c_int) -> c_int { set_nice(nice) }
}

export! {
    unsafe fn task_name_of(task: *mut Task) -> *const c_char {
        task.as_ref().map_or(c"".as_ptr(), |task| task.name.as_ptr())
    }
    unsafe fn task_set_name(name: *const c_char) {
        let name = if name.is_null() { return } else { CStr::from_ptr(name).to_bytes() };
        with_current((), |task| {
            task.name.fill(0);
            let room = task.name.len() - 1;
            task.name.iter_mut().zip(&name[..name.len().min(room)]).for_each(|(slot, &byte)| *slot = byte.cast_signed());
        });
    }
}
