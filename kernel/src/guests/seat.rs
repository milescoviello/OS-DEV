use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, Ordering::*};

use guests::local_apic::LocalApic;

use crate::cpu::{self, local_apic};
use crate::lock::Lock;
use crate::wait::Waiters;

const NOWHERE: i32 = -1;
const NO_MESSAGE: u32 = 0;
const RESET: u32 = 1 << 8;
const START: u32 = 1 << 9;

pub mod mode {
    pub const RUNS: u8 = 0;
    pub const IS_NEW: u8 = 1;
    pub const WAITS_FOR_START: u8 = 2;
    pub const HALTED: u8 = 3;
}

pub struct Seat {
    pub apic: Lock<LocalApic>,
    pub mode: AtomicU8,
    pub has_nmi: AtomicBool,
    /// Both messages in one word: a start that is seen without the reset before it would be ignored.
    messages: AtomicU32,
    runs_on: AtomicI32,
    waiters: Lock<Waiters>,
}

impl Seat {
    pub fn new(number: u8, mode: u8) -> Self {
        Self {
            apic: Lock::new(LocalApic::new(number)),
            mode: AtomicU8::new(mode),
            has_nmi: AtomicBool::new(false),
            messages: AtomicU32::new(NO_MESSAGE),
            runs_on: AtomicI32::new(NOWHERE),
            waiters: Lock::new(Waiters::new()),
        }
    }

    /// Whoever leaves something here for a guest that runs sends its CPU an interrupt after that, which ends the run. So
    /// this comes before the look at what is there.
    pub fn enter(&self) {
        self.runs_on.store(cpu::this() as i32, SeqCst);
    }

    pub fn leave(&self) {
        self.runs_on.store(NOWHERE, SeqCst);
    }

    pub fn wake(&self) {
        if let Ok(cpu) = usize::try_from(self.runs_on.load(SeqCst)) {
            local_apic::poke(cpu);
        } else {
            self.waiters.lock().wake();
        }
    }

    pub fn join(&self) {
        self.waiters.lock().join();
    }

    pub fn leave_waiters(&self) {
        self.waiters.lock().leave();
    }

    pub fn reset(&self) {
        self.messages.store(RESET, SeqCst);
    }

    pub fn start(&self, vector: u8) {
        self.messages.update(SeqCst, SeqCst, |messages| messages & RESET | START | u32::from(vector));
    }

    pub fn take_reset_and_start(&self) -> (bool, Option<u8>) {
        let messages = self.messages.swap(NO_MESSAGE, SeqCst);
        (messages & RESET != 0, (messages & START != 0).then_some(messages as u8))
    }

    pub fn has_message(&self) -> bool {
        self.messages.load(SeqCst) != NO_MESSAGE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_never_comes_without_the_reset_before_it() {
        let seat = Seat::new(1, mode::IS_NEW);
        assert_eq!((seat.has_message(), seat.take_reset_and_start()), (false, (false, None)));
        seat.reset();
        seat.start(9);
        assert_eq!((seat.has_message(), seat.take_reset_and_start()), (true, (true, Some(9))));
        seat.start(0);
        assert_eq!(seat.take_reset_and_start(), (false, Some(0)));
        seat.start(7);
        seat.reset();
        assert_eq!(seat.take_reset_and_start(), (true, None));
    }
}
