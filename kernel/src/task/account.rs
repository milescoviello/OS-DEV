use alloc::vec::Vec;
use core::sync::atomic::AtomicBool;

use super::queue::{QUEUE, ring};
use super::*;
use crate::bindings::task_info_t;
use crate::lock::Lock;
use crate::log;

const LOAD_FRACTION: u32 = 11;
const LOAD_PERIOD_MS: u64 = 5000;
const LOAD_DECAY: [u64; 3] = [1884, 2014, 2037];
const NAME: usize = 24;

static LOAD: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
static NEXT_LOAD_SAMPLE: AtomicU64 = AtomicU64::new(0);

static IS_HALTED: AtomicBool = AtomicBool::new(false);
static HALTED_MS: AtomicU64 = AtomicU64::new(0);

#[unsafe(no_mangle)]
static g_stack_samples: AtomicU64 = AtomicU64::new(0);
#[unsafe(no_mangle)]
static g_stack_offstack: AtomicU64 = AtomicU64::new(0);

struct Deepest {
    left: u64,
    size: u64,
    name: [u8; NAME],
}

static DEEPEST: Lock<Deepest> = Lock::new(Deepest { left: u64::MAX, size: 0, name: [0; NAME] });

/// The timer interrupts a task at any depth, so its own stack pointer says how deep the task was.
pub fn watch_stack() {
    let marker = 0u8;
    let depth = (&raw const marker).addr() as u64;
    with_current((), |task| {
        if task.stack_base == 0 {
            return;
        }
        if depth <= task.stack_base || depth > task.kstack_top {
            g_stack_offstack.fetch_add(1, Relaxed);
            return;
        }
        g_stack_samples.fetch_add(1, Relaxed);
        let left = depth - task.stack_base;
        let mut deepest = DEEPEST.lock();
        if left < deepest.left {
            *deepest = Deepest { left, size: task.kstack_top - task.stack_base, name: [0; NAME] };
            let name = task.name.iter().map(|byte| byte.cast_unsigned());
            deepest.name.iter_mut().zip(name).for_each(|(slot, byte)| *slot = byte);
        }
    });
}

fn count(is_counted: impl Fn(&Task) -> bool) -> usize {
    let running = current();
    if running.is_null() {
        return 0;
    }
    let _queue = QUEUE.lock();
    // SAFETY: the running task is on the ring, and tasks there are not freed while the queue is locked.
    unsafe { ring(running).filter(|&task| is_counted(&*task)).count() }
}

pub fn runnable() -> usize {
    count(|task| task.is_floor == 0 && (task.state == RUNNING || task.state == READY))
}

pub fn sample_load() {
    let now = timer::ms();
    if now < NEXT_LOAD_SAMPLE.load(Relaxed) {
        return;
    }
    NEXT_LOAD_SAMPLE.store(now + LOAD_PERIOD_MS, Relaxed);
    let one = 1 << LOAD_FRACTION;
    let active = (runnable() as u64) << LOAD_FRACTION;
    for (load, decay) in LOAD.iter().zip(LOAD_DECAY) {
        load.store((load.load(Relaxed) * decay + active * (one - decay)) >> LOAD_FRACTION, Relaxed);
    }
}

pub fn count_tick(ms: u64, is_program: bool) {
    let here = this_cpu();
    if cpu::this() == 0 && IS_HALTED.load(Relaxed) {
        HALTED_MS.fetch_add(ms, Relaxed);
        return;
    }
    with_current((), |task| {
        let (of_task, of_cpu) =
            if is_program { (&mut task.utime_ms, &here.user_ms) } else { (&mut task.stime_ms, &here.system_ms) };
        *of_task += ms;
        of_cpu.fetch_add(ms, Relaxed);
    });
}

fn idle_ms(cpu: &Cpu) -> u64 {
    // SAFETY: a CPU's idle task is never freed.
    let Some(idle) = (unsafe { cpu.idle.load(Relaxed).as_ref() }) else { return 0 };
    let since = if idle.state == RUNNING { timer::ms().saturating_sub(idle.last_in) } else { 0 };
    idle.run_ms + since
}

fn halt_until_interrupt() {
    IS_HALTED.store(true, Relaxed);
    cpu::wait_for_interrupt();
    IS_HALTED.store(false, Relaxed);
}

pub fn describe(task: &Task, now: u64) -> task_info_t {
    let since = if task.state == RUNNING { now.saturating_sub(task.last_in) } else { 0 };
    task_info_t {
        id: task.id,
        state: task.state as c_int,
        proc_: task.proc_,
        run_ms: task.run_ms + since,
        nswitch: task.nswitch,
        rq_wait_ms: task.rq_wait_ms,
        wchan: if task.state == BLOCKED { task.wchan } else { 0 },
        nice: task.nice,
        policy: task.policy,
        rt_priority: task.rt_priority,
    }
}

fn runtime() -> u64 {
    with_current(0, |task| task.vruntime)
}

fn test() {
    const YIELDS: u64 = 64;
    let before = runtime();
    (0..YIELDS).for_each(|_| give_way());
    let gained = runtime() - before;
    if gained >= YIELDS {
        log!(
            "[ ok ] sched: 64 sub-millisecond yields advanced vruntime by {gained} (>=64: a yield-spinner cannot \
             starve a lock holder)"
        );
    } else {
        log!("[FAIL] sched: 64 fast yields advanced vruntime by only {gained} (need >=64)");
    }
}

pub fn alive() -> usize {
    count(|task| task.state != DEAD)
}

pub fn blocked() -> usize {
    count(|task| task.is_floor == 0 && task.state == BLOCKED)
}

pub fn switches() -> u64 {
    QUEUE.lock().switches
}

pub fn loads() -> [u64; 3] {
    LOAD.each_ref().map(|load| load.load(Relaxed))
}

pub fn times_of(cpu: usize) -> (u64, u64, u64) {
    let halted = if cpu == 0 { HALTED_MS.load(Relaxed) } else { 0 };
    let cpu = &CPUS[cpu];
    (cpu.user_ms.load(Relaxed), cpu.system_ms.load(Relaxed), idle_ms(cpu) + halted)
}

pub fn all_idle_ms() -> u64 {
    CPUS.iter().map(idle_ms).sum::<u64>() + HALTED_MS.load(Relaxed)
}

fn with_all<T>(look: impl FnOnce(&mut dyn Iterator<Item = task_info_t>) -> T) -> Option<T> {
    let running = current();
    if running.is_null() {
        return None;
    }
    let now = timer::ms();
    let _queue = QUEUE.lock();
    // SAFETY: tasks leave the ring only with the lock.
    Some(unsafe { look(&mut ring(running).map(|task| describe(&*task, now))) })
}

pub fn of_program(id: c_int) -> Option<task_info_t> {
    let is_wanted = |task: &task_info_t| task.id == id && !task.proc_.is_null();
    with_all(|tasks| tasks.fold(None, |found, task| found.or(Some(task).filter(is_wanted))))?
}

pub fn snapshot() -> Option<Vec<task_info_t>> {
    const SPARE: usize = 16;
    let mut all = Vec::new();
    all.try_reserve_exact(count(|_| true) + SPARE).ok()?;
    let room = all.capacity();
    with_all(|tasks| all.extend(tasks.take(room)))?;
    Some(all)
}

export! {
    fn sched_selftest() { test() }
    fn idle_hlt() { halt_until_interrupt() }
    fn task_count() -> c_int { alive() as c_int }
}

export! {
    unsafe fn task_stack_low_water(name: *mut *const c_char, size: *mut u64) -> u64 {
        static NAME_FOR_C: Lock<[u8; NAME]> = Lock::new([0; NAME]);
        let deepest = DEEPEST.lock();
        let mut copy = NAME_FOR_C.lock();
        *copy = deepest.name;
        if copy[0] == 0 {
            copy[0] = b'?';
        }
        name.write(copy.as_ptr().cast());
        size.write(if deepest.size == 0 { 16 * 1024 } else { deepest.size });
        if deepest.left == u64::MAX { 0 } else { deepest.left }
    }
    unsafe fn task_snapshot(out: *mut task_info_t, room: c_int) -> c_int {
        let room = usize::try_from(room).unwrap_or(0);
        let copied = with_all(|tasks| tasks.take(room).enumerate().map(|(at, task)| out.add(at).write(task)).count());
        copied.unwrap_or(0) as c_int
    }
}
