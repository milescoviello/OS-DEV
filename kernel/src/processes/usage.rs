use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::Process;
use super::activity::activity;
use crate::task::{self, Task};
use crate::timer;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Used {
    pub cycles: u64,
    pub kernel_cycles: u64,
    pub waits: u64,
    pub interruptions: u64,
    pub minor_faults: u64,
    pub major_faults: u64,
}

const NUMBERS: usize = 6;

pub struct Sum([AtomicU64; NUMBERS]);

impl Used {
    pub fn by(task: &Task) -> Self {
        let [cycles, kernel_cycles] = task::both_cycles_used_by(task);
        Self { cycles, kernel_cycles, waits: task.nvcsw, interruptions: task.nivcsw, ..Self::default() }
    }

    fn numbers(self) -> [u64; NUMBERS] {
        [self.cycles, self.kernel_cycles, self.waits, self.interruptions, self.minor_faults, self.major_faults]
    }

    fn of_numbers(numbers: [u64; NUMBERS]) -> Self {
        let [cycles, kernel_cycles, waits, interruptions, minor_faults, major_faults] = numbers;
        Self { cycles, kernel_cycles, waits, interruptions, minor_faults, major_faults }
    }

    pub fn plus(self, other: Self) -> Self {
        let (own, other) = (self.numbers(), other.numbers());
        Self::of_numbers(core::array::from_fn(|index| own[index] + other[index]))
    }

    pub fn user_and_system_ns(&self) -> [u64; 2] {
        [self.cycles.saturating_sub(self.kernel_cycles), self.kernel_cycles].map(timer::ns_of_cycles)
    }
}

impl Sum {
    pub const fn new() -> Self {
        Self([const { AtomicU64::new(0) }; NUMBERS])
    }

    pub fn start(&self) {
        self.0.iter().for_each(|number| number.store(0, Relaxed));
    }

    pub fn add(&self, used: Used) {
        self.0.iter().zip(used.numbers()).for_each(|(sum, number)| _ = sum.fetch_add(number, Relaxed));
    }

    pub fn get(&self) -> Used {
        Used::of_numbers(self.0.each_ref().map(|number| number.load(Relaxed)))
    }
}

impl Process {
    pub fn used(self) -> Used {
        let [minor_faults, major_faults] = activity(self).minor_and_major_faults();
        let used = self.with_tasks(|tasks| tasks.map(Used::by).fold(self.0.used_by_ended_threads.get(), Used::plus));
        Used { minor_faults, major_faults, ..used }
    }

    pub fn used_by_children(self) -> Used {
        self.0.used_by_children.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_several_used_adds_up() {
        let used = Used { cycles: 90, kernel_cycles: 30, waits: 1, interruptions: 2, minor_faults: 3, major_faults: 4 };
        let sum = Sum::new();
        sum.add(used);
        sum.add(used.plus(used));
        let all =
            Used { cycles: 270, kernel_cycles: 90, waits: 3, interruptions: 6, minor_faults: 9, major_faults: 12 };
        assert_eq!(sum.get(), all);
        sum.start();
        assert_eq!(sum.get(), Used::default());
    }
}
