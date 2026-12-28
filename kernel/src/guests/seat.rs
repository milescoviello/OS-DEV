use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, Ordering::*};

use guests::local_apic::LocalApic;

use crate::cpu::{self, local_apic};
use crate::lock::Lock;
use crate::wait::Waiters;

const NOWHERE: i32 = -1;
const NO_VECTOR: u32 = u32::MAX;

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
    has_reset: AtomicBool,
    start_vector: AtomicU32,
    runs_on: AtomicI32,
    waiters: Lock<Waiters>,
}

impl Seat {
    pub fn new(number: u8, mode: u8) -> Self {
        Self {
            apic: Lock::new(LocalApic::new(number)),
            mode: AtomicU8::new(mode),
            has_nmi: AtomicBool::new(false),
            has_reset: AtomicBool::new(false),
            start_vector: AtomicU32::new(NO_VECTOR),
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
        self.start_vector.store(NO_VECTOR, SeqCst);
        self.has_reset.store(true, SeqCst);
    }

    pub fn start(&self, vector: u8) {
        self.start_vector.store(vector.into(), SeqCst);
    }

    pub fn take_reset(&self) -> bool {
        self.has_reset.swap(false, SeqCst)
    }

    pub fn take_start(&self) -> Option<u8> {
        u8::try_from(self.start_vector.swap(NO_VECTOR, SeqCst)).ok()
    }

    pub fn has_message(&self) -> bool {
        self.has_reset.load(SeqCst) || self.start_vector.load(SeqCst) != NO_VECTOR
    }
}
