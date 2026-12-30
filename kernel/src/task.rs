pub mod account;
pub mod float_state;
pub mod lock_test;
pub mod new;
mod queue;
mod record;
mod sleep;
mod stop;
mod switch;
#[cfg(test)]
mod tests;
pub mod thread_pointer;
pub mod threads;
pub mod watchpoints;

use core::ffi::{c_char, c_int};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, AtomicU64, Ordering::*};

pub use account::{count_tick, sample_load, watch_stack};
pub use float_state::use_whole as use_whole_float_state;
pub use new::adopt_this_cpu;
pub use queue::changes;
pub use record::{Interrupted, PassesBack, Task};
#[cfg(test)]
pub use sleep::WouldWait;
pub use sleep::{
    can_block, forget_wake, interrupt, look_again, sleep_ms, sleep_until, sleep_until_woken, wait as block,
    wait_only_shortly, wake, wake_sleepers, wake_sleepers_at_ring,
};
pub use stop::{enter_kernel, free_gone, is_gone, is_off_its_stack, leave_kernel, pause, report, resume, stop};
pub use switch::{change_tables, exit, give_way, give_way_to_all, reschedule, tick, uses_tables};
pub use thread_pointer::{REPAIRS, repair as repair_thread_pointer};

use crate::cpu::{self, MOST_CPUS};
use crate::lock::NoInterrupts;
use crate::processes::Copied;
use crate::timer;

const READY: u32 = 0;
const RUNNING: u32 = 1;
pub const BLOCKED: u32 = 2;
pub const DEAD: u32 = 3;
const STOPPED: u32 = 4;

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
    halted: AtomicPtr<Task>,
    root: AtomicU64,
    user_ms: AtomicU64,
    system_ms: AtomicU64,
    idle_ms: AtomicU64,
    kernel_cycles: AtomicU64,
    has_just_switched: AtomicBool,
}

impl Cpu {
    const fn new() -> Self {
        Self {
            current: AtomicPtr::new(null_mut()),
            before: AtomicPtr::new(null_mut()),
            leaving: AtomicPtr::new(null_mut()),
            dying: AtomicPtr::new(null_mut()),
            idle: AtomicPtr::new(null_mut()),
            halted: AtomicPtr::new(null_mut()),
            root: AtomicU64::new(0),
            user_ms: AtomicU64::new(0),
            system_ms: AtomicU64::new(0),
            idle_ms: AtomicU64::new(0),
            kernel_cycles: AtomicU64::new(0),
            has_just_switched: AtomicBool::new(false),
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

/// Linux has these besides the real-time policies. `Usual` is 0, which a new task is made of.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Share {
    Usual = 0,
    Batch = 3,
    WhatIsLeft = 5,
}

impl Task {
    fn weigh(&mut self) {
        const OF_WHAT_IS_LEFT: u32 = 3;
        let is_usual = self.share != Share::WhatIsLeft;
        self.weight = if is_usual { WEIGHTS[(self.nice - NICE.start()) as usize] } else { OF_WHAT_IS_LEFT };
    }

    pub fn set_nice(&mut self, nice: c_int) {
        self.nice = nice.clamp(*NICE.start(), *NICE.end());
        self.weigh();
    }

    fn take_share_of(&mut self, parent: &Self) {
        self.share = parent.share;
        self.timer_slack_ns = parent.timer_slack_ns;
        self.set_nice(if parent.children_get_no_preference { parent.nice.max(0) } else { parent.nice });
    }
}

pub fn set_nice(nice: c_int) -> c_int {
    with_current(0, |task| {
        task.set_nice(nice);
        task.nice
    })
}

/// # Safety
/// `task` is allocated and stays that way.
pub unsafe fn set_nice_of(task: *mut Task, nice: c_int) {
    let _queue = queue::QUEUE.lock();
    // SAFETY: passed on to the caller, and others look at these fields under the same lock.
    unsafe { (*task).set_nice(nice) };
}

pub fn timer_slack_ns() -> u64 {
    const USUAL: u64 = 50_000;
    with_current(USUAL, |task| if task.timer_slack_ns == 0 { USUAL } else { task.timer_slack_ns })
}

pub fn set_timer_slack_ns(ns: u64) {
    with_current((), |task| task.timer_slack_ns = ns);
}

pub fn give_share(new: &mut Task) {
    with_current((), |parent| new.take_share_of(parent));
}

/// # Safety
/// As for `set_nice_of`.
pub unsafe fn set_share_of(task: *mut Task, share: Share, children_get_no_preference: bool) {
    let _queue = queue::QUEUE.lock();
    // SAFETY: as in `set_nice_of`.
    let task = unsafe { &mut *task };
    (task.share, task.children_get_no_preference) = (share, children_get_no_preference);
    task.weigh();
}

pub fn set_policy(policy: c_int, priority: c_int) -> c_int {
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

impl Task {
    fn count_cycles(&mut self) {
        let now = cpu::time_stamp();
        self.run_cycles += now.saturating_sub(self.in_since_cycle);
        self.in_since_cycle = now;
    }

    fn cycles_used(&self) -> u64 {
        self.cycles_used_at(cpu::time_stamp())
    }

    fn cycles_used_at(&self, now: u64) -> u64 {
        let since = if self.state == RUNNING { now.saturating_sub(self.in_since_cycle) } else { 0 };
        self.run_cycles + since
    }

    fn both_cycles_used(&self) -> [u64; 2] {
        let all = self.cycles_used();
        let since = if self.in_kernel > 0 { all.saturating_sub(self.kernel_since) } else { 0 };
        [all, self.kernel_cycles + since]
    }
}

/// A virtual machine that was without a CPU gets the ticks that it lost all at once, so their number says nothing.
pub fn cycles_since_last_tick() -> [u64; 2] {
    with_current([0; 2], |task| {
        let now = task.both_cycles_used();
        let before = core::mem::replace(&mut task.cycles_at_last_tick, now);
        let [all, in_kernel] = [0, 1].map(|at| now[at].saturating_sub(before[at]));
        [all.saturating_sub(in_kernel), all]
    })
}

/// For a task that another CPU may be starting or stopping right now, which changes its state and its times together.
pub fn cycles_used_by(task: &Task) -> u64 {
    let _queue = queue::QUEUE.lock();
    task.cycles_used()
}

/// All of them, and those of them that it was in the kernel.
pub fn both_cycles_used_by(task: &Task) -> [u64; 2] {
    let _queue = queue::QUEUE.lock();
    task.both_cycles_used()
}

pub fn cycles_used() -> u64 {
    with_current(0, |task| task.cycles_used())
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

pub fn nice() -> c_int {
    with_current(0, |task| task.nice)
}

pub fn policy() -> c_int {
    with_current(-1, |task| task.policy)
}

pub fn priority() -> c_int {
    with_current(-1, |task| task.rt_priority)
}

pub fn highest_priority(policy: c_int) -> c_int {
    priorities(policy).map_or(-1, |range| *range.end())
}

pub fn lowest_priority(policy: c_int) -> c_int {
    priorities(policy).map_or(-1, |range| *range.start())
}

pub fn set_own_affinity(mask: u32) -> c_int {
    set_affinity(mask)
}

pub fn own_affinity() -> u32 {
    with_current(0, |task| task.affinity & online())
}

pub fn passes_back() -> PassesBack {
    with_current(PassesBack::default(), |task| task.passes_back)
}

pub fn pass_back(new: PassesBack) {
    with_current((), |task| task.passes_back = new)
}

pub fn set_robust_list(list: u64) {
    with_current((), |task| task.robust = list)
}

pub fn rename(name: &[u8]) {
    with_current((), |task| {
        task.name.fill(0);
        let room = task.name.len() - 1;
        task.name.iter_mut().zip(&name[..name.len().min(room)]).for_each(|(slot, &byte)| *slot = byte.cast_signed());
    });
}

pub fn name() -> Copied<16> {
    with_current([0; 16], |task| task.name).map(c_char::cast_unsigned).into()
}

pub fn task_set_nice(nice: c_int) -> c_int {
    set_nice(nice)
}
