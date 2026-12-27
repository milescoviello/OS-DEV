use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::Process;
use crate::task::{self, Task};
use crate::timer;

/// The cycle counter says how long it was in all, and the clock tick which part of that the program had.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Used {
    pub cycles: u64,
    pub user_ms: u64,
    pub system_ms: u64,
}

pub struct Sum {
    cycles: AtomicU64,
    user_ms: AtomicU64,
    system_ms: AtomicU64,
}

impl Used {
    pub fn by(task: &Task) -> Self {
        Self { cycles: task::cycles_used_by(task), user_ms: task.utime_ms, system_ms: task.stime_ms }
    }

    pub fn by_this_task() -> Self {
        let task::Usage { user_ms, system_ms, .. } = task::usage();
        Self { cycles: task::cycles_used(), user_ms, system_ms }
    }

    pub fn plus(self, other: Self) -> Self {
        Self {
            cycles: self.cycles + other.cycles,
            user_ms: self.user_ms + other.user_ms,
            system_ms: self.system_ms + other.system_ms,
        }
    }

    fn split(&self, all: u64) -> [u64; 2] {
        let ticks = u128::from(self.user_ms + self.system_ms).max(1);
        let system = (u128::from(all) * u128::from(self.system_ms) / ticks) as u64;
        [all - system, system]
    }

    pub fn user_and_system_ns(&self) -> [u64; 2] {
        self.split(timer::ns_of_cycles(self.cycles))
    }
}

impl Sum {
    pub const fn new() -> Self {
        Self { cycles: AtomicU64::new(0), user_ms: AtomicU64::new(0), system_ms: AtomicU64::new(0) }
    }

    pub fn start(&self) {
        [&self.cycles, &self.user_ms, &self.system_ms].into_iter().for_each(|part| part.store(0, Relaxed));
    }

    pub fn add(&self, used: Used) {
        self.cycles.fetch_add(used.cycles, Relaxed);
        self.user_ms.fetch_add(used.user_ms, Relaxed);
        self.system_ms.fetch_add(used.system_ms, Relaxed);
    }

    pub fn get(&self) -> Used {
        Used {
            cycles: self.cycles.load(Relaxed),
            user_ms: self.user_ms.load(Relaxed),
            system_ms: self.system_ms.load(Relaxed),
        }
    }
}

impl Process {
    pub fn used(self) -> Used {
        self.with_tasks(|tasks| tasks.map(Used::by).fold(self.0.used_by_ended_threads.get(), Used::plus))
    }

    pub fn used_by_children(self) -> Used {
        self.0.used_by_children.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_is_split_as_the_ticks_say() {
        let used = |user_ms, system_ms| Used { cycles: 0, user_ms, system_ms };
        assert_eq!(used(0, 0).split(900), [900, 0]);
        assert_eq!(used(20, 10).split(900), [600, 300]);
        assert_eq!(used(0, 10).split(900), [0, 900]);
        assert_eq!(used(u64::MAX / 4, u64::MAX / 4).split(u64::MAX), [u64::MAX / 2 + 1, u64::MAX / 2]);
    }
}
