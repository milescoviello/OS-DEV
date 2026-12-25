use alloc::boxed::Box;
use core::time::Duration;

use crate::Card;

macro_rules! say {
    ($registers:expr, $($message:tt)*) => { $registers.card.log(format_args!($($message)*)) };
}
pub(crate) use say;

const CHECKED: [u32; 3] = [0x00_1700, 0x00_0200, 0x02_2400];
const TICK: Duration = Duration::from_millis(1);

/// The card answers for a register that cannot be reached with a code in this range.
pub fn is_error(value: u32) -> bool {
    value & 0xFFF0_0000 == 0xBAD0_0000
}

pub struct Registers {
    pub card: Box<dyn Card + Send>,
    may_write: bool,
}

impl Registers {
    pub fn new(card: Box<dyn Card + Send>, may_write: bool) -> Self {
        Self { card, may_write }
    }

    pub fn may_write(&self) -> bool {
        self.may_write
    }

    pub fn allow_writes(&mut self, may_write: bool) {
        self.may_write = may_write;
    }

    pub fn read(&mut self, register: u32) -> u32 {
        self.card.read(register)
    }

    pub fn write(&mut self, register: u32, value: u32) {
        if self.may_write {
            self.card.write(register, value);
        }
    }

    pub fn change(&mut self, register: u32, cleared: u32, set: u32) {
        let value = self.read(register);
        self.write(register, value & !cleared | set);
    }

    pub fn poll(&mut self, most_ms: u32, mut is_done: impl FnMut(&mut Self) -> bool) -> bool {
        for _ in 0..=most_ms {
            if is_done(self) {
                return true;
            }
            self.card.wait(TICK);
        }
        false
    }

    pub fn wait_for(&mut self, register: u32, mask: u32, wanted: u32, most_ms: u32) -> bool {
        self.poll(most_ms, |registers| registers.read(register) & mask == wanted)
    }

    pub fn check_writes(&mut self) {
        for register in CHECKED {
            let before = self.read(register);
            if is_error(before) {
                say!(self, "register {register:#08x} cannot be reached: {before:#010x}");
                continue;
            }
            self.card.write(register, before ^ 1);
            let after = self.read(register);
            self.card.write(register, before);
            if after != before ^ 1 {
                say!(self, "register {register:#08x} does not keep what is written to it");
            }
        }
    }
}
