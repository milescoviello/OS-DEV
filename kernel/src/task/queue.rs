use super::*;
use crate::lock::Lock;
use crate::timer::NS_PER_MS;

/// Every task is on one ring, whatever its state. The lock guards the ring and each task's state and place in time.
pub static QUEUE: Lock<Queue> = Lock::new(Queue::new());
static CHANGES: AtomicU64 = AtomicU64::new(0);

/// A CPU that wants to rest compares this with what it was before it looked for work.
pub fn changes() -> u64 {
    CHANGES.load(SeqCst)
}

pub fn note_change() {
    CHANGES.fetch_add(1, Relaxed);
}

/// How far a task can run ahead of the others. Without a limit, one that gave way a million times would wait until they
/// have used as much time.
const MOST_AHEAD: u64 = 150 * NS_PER_MS;

/// Tasks that mostly wait, such as those behind a window, have to run before those that never do.
const HEAD_START: u64 = 3 * NS_PER_MS;

pub struct Queue {
    least_runtime: u64,
    pub switches: u64,
}

/// # Safety
/// The queue is locked, and `first` is on the ring.
pub unsafe fn ring(first: *mut Task) -> impl Iterator<Item = *mut Task> {
    // SAFETY: tasks on the ring are not freed, and the lock keeps the links as they are.
    core::iter::successors(Some(first), move |&task| Some(unsafe { (*task).next }).filter(|&next| next != first))
}

/// # Safety
/// The queue is locked, `task` is not on the ring and `place` is.
pub unsafe fn insert_after(place: *mut Task, task: *mut Task) {
    // SAFETY: passed on to the caller.
    unsafe {
        (*task).next = (*place).next;
        (*place).next = task;
    }
}

/// # Safety
/// The queue is locked and `task` is on the ring with at least one other task.
pub unsafe fn remove(task: *mut Task) {
    // SAFETY: passed on to the caller.
    unsafe {
        if let Some(before) = ring(task).last() {
            (*before).next = (*task).next;
        }
    }
}

pub fn is_on_a_cpu(task: *mut Task) -> bool {
    CPUS.iter().any(|cpu| cpu.uses(task))
}

pub fn catch_up(task: &mut Task) {
    task.vruntime = task.vruntime.max(QUEUE.lock().least_runtime);
}

impl Task {
    fn may_run_here(&self) -> bool {
        self.is_floor == 0 && self.may_run_on(cpu::this())
    }

    fn weighted(&self, ns: u64) -> u64 {
        let weight = u64::from(if self.weight == 0 { NORMAL_WEIGHT } else { self.weight });
        ns * u64::from(NORMAL_WEIGHT) / weight
    }

    /// The numbers of a running task are as old as its turn.
    fn vruntime_at(&self, now: u64) -> u64 {
        self.vruntime + self.weighted(now.saturating_sub(self.last_in))
    }

    pub fn is_ahead_of(&self, other: &Self, now: u64) -> Option<u64> {
        const WORTH_A_SWITCH: u64 = NS_PER_MS;
        match (self.policy, other.policy) {
            (NORMAL, NORMAL) => {
                self.vruntime_at(now).checked_sub(other.vruntime).filter(|&ahead| ahead >= WORTH_A_SWITCH)
            }
            (NORMAL, _) => Some(u64::MAX),
            (_, NORMAL) => None,
            _ => (self.rt_priority < other.rt_priority).then_some(u64::MAX - 1),
        }
    }

    pub fn may_run_on(&self, cpu: usize) -> bool {
        match usize::try_from(self.pin_core) {
            Ok(only) => only == cpu,
            Err(_) => self.affinity >> cpu & 1 != 0,
        }
    }

    fn is_waiting(&self, running: *const Self) -> bool {
        self.state == READY || self.state == RUNNING && core::ptr::eq(self, running)
    }
}

impl Queue {
    pub const fn new() -> Self {
        Self { least_runtime: 0, switches: 0 }
    }

    pub fn least_runtime(&self) -> u64 {
        self.least_runtime
    }

    pub fn is_at_the_limit(&self, task: &Task) -> bool {
        task.vruntime >= self.least_runtime + MOST_AHEAD
    }

    pub fn make_ready(&self, task: &mut Task) {
        note_change();
        task.wake_at = 0;
        task.state = READY;
        task.ready_since = timer::ms();
        // A task that slept long would otherwise run alone until it has used as much time as the others.
        task.vruntime = task.vruntime.max(self.least_runtime.saturating_sub(HEAD_START));
    }

    /// A wake-up that came while the task's stack was still in use has waited for this.
    pub fn let_go(&self, task: &mut Task, was_preempted: bool) -> bool {
        if was_preempted {
            task.nivcsw += 1;
            if task.state == RUNNING {
                task.state = READY;
                task.ready_since = timer::ms();
                note_change();
                return true;
            }
        } else if task.state == BLOCKED && task.wake_at != 0 && task.wake_at <= timer::ns() {
            task.wake_pending = 0;
            self.make_ready(task);
            return true;
        }
        false
    }

    pub fn charge(&self, task: &mut Task, now: u64, least: u64) {
        let used = now.saturating_sub(task.last_in);
        task.last_in = now;
        task.run_ns += used;
        task.count_cycles();
        if task.is_floor == 0 {
            let charged = task.vruntime + task.weighted(used.max(least));
            let most = task.vruntime.max(self.least_runtime + MOST_AHEAD);
            task.vruntime = charged.min(most).max(self.least_runtime.saturating_sub(HEAD_START));
        }
        if task.policy == ROUND_ROBIN && task.rt_ticks > 0 {
            task.rt_ticks -= 1;
        }
    }

    /// # Safety
    /// This queue is locked, and `running` is on the ring.
    pub unsafe fn choose(&mut self, running: *mut Task) -> Option<*mut Task> {
        // SAFETY: tasks on the ring are not freed while the queue is locked.
        unsafe {
            let can_run = |task: &*mut Task| (**task).is_waiting(running) && (**task).may_run_here();
            let from_next = || ring((*running).next).filter(can_run);
            let (mut least, mut top, mut fairest) = (None, None, None::<*mut Task>);
            // One walk for all three: most tasks sleep, and with hundreds of them each walk takes longer than the switch.
            for task in ring((*running).next).filter(|&task| matches!((*task).state, READY | RUNNING)) {
                let vruntime = (*task).vruntime;
                if (*task).is_floor == 0 && (*task).policy == NORMAL {
                    least = Some(least.map_or(vruntime, |least: u64| least.min(vruntime)));
                }
                if !can_run(&task) {
                    continue;
                }
                if (*task).policy != NORMAL {
                    top = top.max(Some((*task).rt_priority));
                }
                if fairest.is_none_or(|best| vruntime < (*best).vruntime) {
                    fairest = Some(task);
                }
            }
            // The least of all CPUs, so that a task that is alone on one of them does not drag the others along.
            self.least_runtime = self.least_runtime.max(least.unwrap_or(0));
            let Some(top) = top else { return fairest };
            let is_top = |task: *mut Task| (*task).policy != NORMAL && (*task).rt_priority == top;
            let keeps_turn = can_run(&running) && is_top(running);
            if keeps_turn && !((*running).policy == ROUND_ROBIN && (*running).rt_ticks <= 0) {
                return Some(running);
            }
            let next = from_next().find(|&task| is_top(task)).unwrap_or(running);
            if keeps_turn {
                (*running).rt_ticks = ROUND_TICKS;
            }
            if next != running && (*next).policy == ROUND_ROBIN {
                (*next).rt_ticks = ROUND_TICKS;
            }
            Some(next)
        }
    }

    /// # Safety
    /// As for `choose`.
    pub unsafe fn put_last(&self, running: *mut Task) -> bool {
        // SAFETY: as in `choose`.
        unsafe {
            let ready = ring(running).filter(|&task| (*task).state == READY && (*task).may_run_here());
            let last = ready.map(|task| (*task).vruntime).max();
            (*running).vruntime = (*running).vruntime.max(last.map_or(0, |last| last + 1));
            last.is_some()
        }
    }

    /// # Safety
    /// This queue is locked, and `first` is on the ring.
    pub unsafe fn choose_ready(&self, first: *mut Task) -> Option<*mut Task> {
        // SAFETY: as in `choose`.
        unsafe {
            let ready = ring(first).filter(|&task| (*task).state == READY && (*task).may_run_here());
            ready.min_by_key(|&task| (*task).vruntime)
        }
    }
}
